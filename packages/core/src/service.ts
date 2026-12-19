import { execFile } from 'node:child_process';
import { existsSync, lstatSync, realpathSync } from 'node:fs';
import { delimiter as pathDelimiter, win32 as winPath } from 'node:path';
import { promisify } from 'node:util';
import { CoreError, asCoreError } from './errors.js';
import { hashJson, newId, normalizePathEntry, normalizeWindowsPath, sha256, stableStringify } from './hash.js';
import {
  InMemoryPathLeaseStore,
  pathLeaseSnapshotForState,
  withAppOwnedLease,
  withoutAppOwnedLease,
} from './path-lease.js';
import {
  emptyRuntimeState,
  InMemoryPlanStore,
  JsonPathLeaseStore,
  JsonPlanStore,
  JsonStateStore,
} from './persistence.js';
import { probePhpExecutable } from './php.js';
import type {
  ApplyEnvironmentChangeInput,
  ChangePlan,
  CoreServiceOptions,
  EnvironmentChangeInput,
  EnvironmentChangeAction,
  EnvironmentScope,
  FileSystemProbe,
  OperationRecord,
  PathLeaseState,
  PlanStore,
  ProcessProbe,
  RuntimeCatalogEntry,
  RuntimeRecord,
  RuntimeState,
  StoredChangePlan,
  StateStore,
} from './types.js';

const execFileAsync = promisify(execFile);

const defaultFileSystem: FileSystemProbe = {
  exists: (path) => existsSync(path),
  isFile: (path) => {
    try {
      return lstatSync(path).isFile();
    } catch {
      return false;
    }
  },
  realPath: (path) => {
    try {
      return realpathSync.native(path);
    } catch {
      return path;
    }
  },
  isReparsePoint: (path) => {
    try {
      return lstatSync(path).isSymbolicLink();
    } catch {
      return false;
    }
  },
};

const defaultProcessProbe: ProcessProbe = {
  async run(executablePath, args, options) {
    try {
      const result = await execFileAsync(executablePath, args, {
        encoding: 'utf8',
        windowsHide: true,
        maxBuffer: 1024 * 1024,
        timeout: options?.timeoutMs ?? 5_000,
      });
      return { exitCode: 0, stdout: String(result.stdout), stderr: String(result.stderr) };
    } catch (error) {
      const candidate = error as { code?: unknown; stdout?: unknown; stderr?: unknown; message?: unknown };
      const exitCode = typeof candidate.code === 'number' ? candidate.code : 1;
      return {
        exitCode,
        stdout: typeof candidate.stdout === 'string' ? candidate.stdout : '',
        stderr: typeof candidate.stderr === 'string' ? candidate.stderr : String(candidate.message ?? error),
      };
    }
  },
};

function defaultScannerPaths(dataRoot: string): string[] {
  const candidates = [
    ...(process.env.PATH ?? '').split(pathDelimiter),
    `${dataRoot}\\versions\\php`,
    process.env.LOCALAPPDATA ? `${process.env.LOCALAPPDATA}\\Programs` : '',
    process.env.ProgramFiles ? `${process.env.ProgramFiles}\\PHP` : '',
    process.env['ProgramFiles(x86)'] ? `${process.env['ProgramFiles(x86)']}\\PHP` : '',
    process.env.USERPROFILE ? `${process.env.USERPROFILE}\\scoop\\apps\\php\\current` : '',
  ];
  const seen = new Set<string>();
  return candidates.filter((candidate) => {
    const trimmed = candidate.trim();
    if (!trimmed) return false;
    const key = normalizePathEntry(trimmed);
    if (seen.has(key)) return false;
    seen.add(key);
    return true;
  });
}

type InternalPlan = StoredChangePlan;

function nowIso(now: () => Date): string {
  return now().toISOString();
}

function clone<T>(value: T): T {
  return structuredClone(value);
}

function joinWindowsPath(directory: string, file: string): string {
  return `${directory.replace(/[\\/]+$/, '')}\\${file}`;
}

function resolvePhpCandidate(path: string, fileSystem: FileSystemProbe): string {
  return fileSystem.isFile(path) ? path : joinWindowsPath(path, 'php.exe');
}

function normalizeAction(action: string): EnvironmentChangeAction {
  if (action === 'runtime.enable') return 'enable';
  if (action === 'runtime.disable') return 'disable';
  if (action === 'register_path') return 'runtime.add';
  if (action === 'runtime.add' || action === 'enable' || action === 'disable' || action === 'switch') return action;
  throw new CoreError('INVALID_INPUT', `Unsupported environment change action: ${action}.`);
}

function stateHash(state: RuntimeState): string {
  return hashJson({ runtimes: state.runtimes, pathLease: state.pathLease });
}

function phpMinor(runtime: RuntimeRecord): string | undefined {
  return runtime.version?.match(/^\d+\.\d+(?=\.|$)/)?.[0];
}

function manualRegistration(probed: RuntimeRecord, runtimes: RuntimeRecord[]): RuntimeRecord {
  const previous = runtimes.find((runtime) => runtime.id === probed.id);
  return {
    ...probed,
    availability: probed.availability === 'unsupported' ? 'unsupported' : 'manual',
    ownership: 'manual',
    activation: previous?.activation ?? 'disabled',
    firstSeenAt: previous?.firstSeenAt ?? probed.firstSeenAt,
  };
}

function updateRuntimeActivation(
  runtimes: RuntimeRecord[],
  action: 'enable' | 'disable' | 'switch',
  target: RuntimeRecord,
): RuntimeRecord[] {
  const minor = target.family === 'php' ? phpMinor(target) : undefined;
  return runtimes.map((runtime) => {
    if (runtime.id === target.id) {
      return { ...runtime, activation: action === 'disable' ? 'disabled' : 'active' };
    }
    if (action === 'disable' || runtime.family !== target.family || runtime.activation !== 'active') return runtime;
    const replaces = runtime.family === 'php' ? minor !== undefined && phpMinor(runtime) === minor : action === 'switch';
    return replaces ? { ...runtime, activation: 'disabled' } : runtime;
  });
}

function upsertRuntime(runtimes: RuntimeRecord[], next: RuntimeRecord): RuntimeRecord[] {
  const index = runtimes.findIndex((runtime) => runtime.id === next.id);
  if (index === -1) return [...runtimes, next];
  const copy = [...runtimes];
  copy[index] = next;
  return copy;
}

export class CoreService {
  private readonly stateStore: StateStore;
  private readonly pathLeaseStore;
  private readonly fileSystem: FileSystemProbe;
  private readonly processProbe: ProcessProbe;
  private readonly scannerPaths: string[];
  private readonly appBinPath: string;
  private readonly catalog: RuntimeCatalogEntry[];
  private readonly now: () => Date;
  private readonly planTtlMs: number;
  private readonly planStore: PlanStore;
  private readonly idempotency = new Map<string, OperationRecord>();

  public constructor(options: CoreServiceOptions = {}) {
    const dataRoot = process.env.LOCALAPPDATA
      ? `${process.env.LOCALAPPDATA}\\cxszn-menv`
      : 'C:\\Users\\Default\\AppData\\Local\\cxszn-menv';
    this.stateStore = options.stateStore ?? new JsonStateStore(`${dataRoot}\\state.json`);
    this.pathLeaseStore = options.pathLeaseStore ?? (options.stateStore ? new InMemoryPathLeaseStore() : new JsonPathLeaseStore(`${dataRoot}\\path-lease.json`));
    this.planStore = options.planStore ?? (options.stateStore ? new InMemoryPlanStore() : new JsonPlanStore(`${dataRoot}\\plans.json`));
    this.fileSystem = options.fileSystem ?? defaultFileSystem;
    this.processProbe = options.processProbe ?? defaultProcessProbe;
    this.scannerPaths = options.scannerPaths ?? defaultScannerPaths(dataRoot);
    const defaultAppBinPath = process.env.LOCALAPPDATA
      ? `${process.env.LOCALAPPDATA}\\cxszn-menv\\bin`
      : 'C:\\Users\\Default\\AppData\\Local\\cxszn-menv\\bin';
    this.appBinPath = normalizeWindowsPath(options.appBinPath ?? defaultAppBinPath);
    this.catalog = options.catalog ? clone(options.catalog) : [];
    this.now = options.now ?? (() => new Date());
    this.planTtlMs = options.planTtlMs ?? 10 * 60 * 1000;
  }

  public async getEnvironmentState(_input?: unknown): Promise<RuntimeState> {
    const state = await this.loadState();
    return clone(state);
  }

  public async scanInstalledRuntimes(input?: unknown): Promise<RuntimeState> {
    const requestedFamily = typeof input === 'object' && input !== null
      ? (input as { family?: unknown; runtimeFamily?: unknown }).family
        ?? (input as { family?: unknown; runtimeFamily?: unknown }).runtimeFamily
      : undefined;
    if (requestedFamily !== undefined && requestedFamily !== 'php') {
      throw new CoreError('UNSUPPORTED_RUNTIME', `Runtime family ${String(requestedFamily)} is not implemented in this release.`);
    }
    const state = await this.loadState();
    const discovered: RuntimeRecord[] = [];
    const seen = new Set<string>();
    for (const configuredPath of this.scannerPaths) {
      const candidate = resolvePhpCandidate(configuredPath, this.fileSystem);
      const key = normalizePathEntry(candidate);
      if (seen.has(key)) continue;
      seen.add(key);
      if (!this.fileSystem.exists(candidate) || this.isAppOwnedPhpShim(candidate)) continue;
      try {
        discovered.push(await probePhpExecutable(candidate, this.fileSystem, this.processProbe, this.now));
      } catch (error) {
        const coreError = asCoreError(error, 'PROBE_FAILED');
        discovered.push({
          id: `php_${sha256(normalizeWindowsPath(candidate).toLocaleLowerCase('en-US')).slice(0, 24)}`,
          family: 'php',
          version: null,
          executablePath: normalizeWindowsPath(candidate),
          rootPath: normalizeWindowsPath(candidate).replace(/[\\/][^\\/]+$/, ''),
          architecture: 'unknown',
          threadSafety: 'unknown',
          availability: 'invalid-path',
          ownership: 'detected-unmanaged',
          activation: 'disabled',
          health: 'error',
          ini: { source: 'unknown', path: null },
          legacy: false,
          diagnostics: [coreError.message],
          firstSeenAt: nowIso(this.now),
          lastCheckedAt: nowIso(this.now),
        });
      }
    }

    const observedPaths = new Set(discovered.map((runtime) => normalizePathEntry(runtime.executablePath)));
    const previousPhp = state.runtimes.filter((runtime) => runtime.family === 'php');
    const retained = state.runtimes.filter((runtime) => runtime.family !== 'php' || (
      (runtime.ownership !== 'detected-unmanaged' || runtime.activation !== 'disabled')
      && !observedPaths.has(normalizePathEntry(runtime.executablePath))
      && !this.isAppOwnedPhpShim(runtime.executablePath)
    ));
    state.runtimes = [...retained, ...discovered.map((probed) => {
      const previous = previousPhp.find((runtime) => normalizePathEntry(runtime.executablePath) === normalizePathEntry(probed.executablePath));
      return previous ? {
        ...probed,
        id: previous.id,
        version: probed.version ?? previous.version,
        ownership: previous.ownership,
        availability: previous.ownership === 'detected-unmanaged' ? probed.availability : previous.availability,
        activation: previous.activation,
        firstSeenAt: previous.firstSeenAt,
      } : probed;
    })];
    state.pathLease = await this.readPathLease();
    await this.saveState(state);
    return clone(state);
  }

  public async verifyRuntimePath(path: string, family?: string): Promise<RuntimeRecord> {
    if (family !== undefined && family !== 'php') {
      throw new CoreError('UNSUPPORTED_RUNTIME', `Runtime family ${family} is not implemented in this release.`);
    }
    const candidate = resolvePhpCandidate(path, this.fileSystem);
    this.rejectAppOwnedPhpShim(candidate);
    return probePhpExecutable(candidate, this.fileSystem, this.processProbe, this.now);
  }

  public async listRuntimeCatalog(kind?: string | { runtimeFamily?: string }): Promise<RuntimeCatalogEntry[]> {
    const family = typeof kind === 'string' ? kind : kind?.runtimeFamily;
    return clone(family ? this.catalog.filter((entry) => entry.family === family) : this.catalog);
  }

  public async planEnvironmentChange(input: EnvironmentChangeInput | Record<string, unknown>): Promise<ChangePlan> {
    if (!input || typeof input !== 'object') throw new CoreError('INVALID_INPUT', 'A change request is required.');
    const request = input as EnvironmentChangeInput;
    const action = normalizeAction(String(request.action ?? ''));
    // User-scope activation is the product default. A caller may explicitly
    // request process scope for a session-owned environment.
    const scope: EnvironmentScope = request.scope ?? 'user';
    const state = await this.loadState();
    let runtimeId = request.runtimeId;
    let runtimeSnapshot: RuntimeRecord | undefined;
    let runtimePath: string | undefined;

    if (action === 'runtime.add') {
      if (!request.path) throw new CoreError('INVALID_INPUT', 'runtime.add requires a path.');
      const probed = await this.verifyRuntimePath(request.path);
      runtimeSnapshot = manualRegistration(probed, state.runtimes);
      runtimeId = probed.id;
      runtimePath = probed.executablePath;
    } else if (request.path) {
      throw new CoreError('INVALID_INPUT', 'Register a path with runtime.add before enabling, disabling, or switching it.');
    }

    if (!runtimeId) throw new CoreError('INVALID_INPUT', 'A runtimeId or verified path is required.');
    const before = state.pathLease;
    const createdAt = this.now();
    const after = this.activationChange(state, { action, runtimeId, targetRuntimeId: request.targetRuntimeId ?? null, scope }, () => createdAt).pathLease;
    const planId = newId('plan');
    const expiresAt = new Date(createdAt.getTime() + this.planTtlMs).toISOString();
    const hashable = {
      schemaVersion: '1' as const,
      action,
      runtimeId,
      targetRuntimeId: request.targetRuntimeId ?? null,
      scope,
      createdAt: createdAt.toISOString(),
      expiresAt,
      currentStateHash: stateHash({ ...state, pathLease: before }),
      pathBefore: before,
      pathAfter: after,
      runtimePath: runtimePath ?? null,
      runtimeSnapshot: runtimeSnapshot ?? null,
    };
    const plan: InternalPlan = {
      schemaVersion: '1',
      planId,
      planHash: sha256(stableStringify(hashable)),
      action,
      runtimeId,
      targetRuntimeId: request.targetRuntimeId ?? null,
      scope,
      createdAt: createdAt.toISOString(),
      expiresAt,
      currentStateHash: hashable.currentStateHash,
      pathBefore: before,
      pathAfter: after,
      requiresConfirmation: true,
      confirmationTokenHash: null,
      confirmedBy: null,
      appliedOperationId: null,
      ...(runtimePath === undefined ? {} : { runtimePath }),
      ...(runtimeSnapshot === undefined ? {} : { runtimeSnapshot }),
    };
    await this.planStore.save(plan);
    return clone(plan);
  }

  public async confirmPlan(planId: string, actor = 'user'): Promise<string> {
    const plan = await this.planStore.get(planId);
    if (!plan) throw new CoreError('PLAN_NOT_FOUND', `Plan ${planId} was not found.`);
    if (new Date(plan.expiresAt).getTime() <= this.now().getTime()) {
      throw new CoreError('PLAN_EXPIRED', 'The change plan has expired.', { retryable: true });
    }
    const token = `${plan.planId}.${newId('confirm')}`;
    plan.confirmationTokenHash = sha256(token);
    plan.confirmedBy = actor;
    await this.planStore.save(plan);
    return token;
  }

  public async applyEnvironmentChange(input: ApplyEnvironmentChangeInput): Promise<OperationRecord> {
    if (!input.idempotencyKey || input.idempotencyKey.trim() === '') {
      throw new CoreError('IDEMPOTENCY_REQUIRED', 'A non-empty idempotencyKey is required.');
    }
    const existing = this.idempotency.get(input.idempotencyKey);
    if (existing) {
      if (existing.planId !== input.planId) throw new CoreError('IDEMPOTENCY_CONFLICT', 'The idempotency key was used for another plan.');
      return clone(existing);
    }
    const plan = await this.planStore.get(input.planId);
    if (!plan) throw new CoreError('PLAN_NOT_FOUND', `Plan ${input.planId} was not found.`);
    if (new Date(plan.expiresAt).getTime() <= this.now().getTime()) throw new CoreError('PLAN_EXPIRED', 'The change plan has expired.', { retryable: true });
    if (input.planHash && input.planHash !== plan.planHash) throw new CoreError('PLAN_STALE', 'The plan hash does not match the current plan.');
    if (!input.confirmationToken) throw new CoreError('CONFIRMATION_REQUIRED', 'A user confirmation token is required.', { nextActions: ['Confirm the plan, then retry apply.'] });
    if (!plan.confirmationTokenHash || sha256(input.confirmationToken) !== plan.confirmationTokenHash) {
      throw new CoreError('CONFIRMATION_INVALID', 'The confirmation token is invalid or has expired.');
    }
    if (input.actor && plan.confirmedBy && input.actor !== plan.confirmedBy) throw new CoreError('CONFIRMATION_INVALID', 'The confirmation actor does not match the plan confirmer.');

    const state = await this.loadState();
    const persistedExisting = state.operations.find((candidate) => candidate.idempotencyKey === input.idempotencyKey);
    if (persistedExisting) {
      if (persistedExisting.planId !== input.planId) throw new CoreError('IDEMPOTENCY_CONFLICT', 'The idempotency key was used for another plan.');
      this.idempotency.set(input.idempotencyKey, clone(persistedExisting));
      return clone(persistedExisting);
    }
    const currentPath = await this.readPathLease();
    const currentHash = stateHash({ ...state, pathLease: currentPath });
    if (currentHash !== plan.currentStateHash) throw new CoreError('PLAN_STALE', 'The environment changed after the plan was created.', { retryable: true });
    const activation = this.activationChange({ ...state, pathLease: currentPath }, plan, () => new Date(plan.pathAfter.updatedAt ?? plan.createdAt));
    if (stableStringify(activation.pathLease) !== stableStringify(plan.pathAfter)) {
      throw new CoreError('PLAN_STALE', 'The activation preview has changed. Recreate the plan.', { retryable: true });
    }

    const operationId = newId('op');
    const startedAt = nowIso(this.now);
    const operation: OperationRecord = {
      operationId,
      planId: plan.planId,
      idempotencyKey: input.idempotencyKey,
      action: plan.action,
      runtimeId: plan.runtimeId,
      status: 'running',
      createdAt: startedAt,
      updatedAt: startedAt,
    };

    state.operations = [...state.operations, operation];
    await this.saveState(state);

    let writtenLease: PathLeaseState | undefined;
    try {
      if (plan.action === 'runtime.add') {
        if (!plan.runtimePath) throw new CoreError('INVALID_INPUT', 'The runtime.add plan has no executable path.');
        const verified = await this.verifyRuntimePath(plan.runtimePath);
        state.runtimes = upsertRuntime(state.runtimes, manualRegistration(verified, state.runtimes));
      } else {
        if (activation.pathLease !== currentPath) {
          writtenLease = await this.pathLeaseStore.write(activation.pathLease, currentPath.hash);
        }
        state.runtimes = activation.runtimes;
      }
      state.pathLease = await this.readPathLease();
      const latestState = await this.loadState();
      const persistedOperation = latestState.operations.find((candidate) => candidate.operationId === operationId);
      if (persistedOperation?.status === 'cancelled') {
        throw new CoreError('OPERATION_CANCELLED', 'The operation was cancelled before completion.');
      }
      operation.status = 'succeeded';
      operation.updatedAt = nowIso(this.now);
      state.operations = state.operations.map((candidate) => candidate.operationId === operationId ? operation : candidate);
      await this.saveState(state);
    } catch (error) {
      if (writtenLease) {
        try {
          const current = await this.pathLeaseStore.read();
          if (stableStringify(current) === stableStringify(writtenLease)) {
            await this.pathLeaseStore.write(currentPath, current.hash);
          }
        } catch {
          // Preserve the original failure; the next doctor run can expose a lease conflict.
        }
      }
      const coreError = asCoreError(error);
      const latestState = await this.loadState();
      const persistedOperation = latestState.operations.find((candidate) => candidate.operationId === operationId);
      if (persistedOperation?.status === 'cancelled') {
        throw coreError.code === 'OPERATION_CANCELLED'
          ? coreError
          : new CoreError('OPERATION_CANCELLED', 'The operation was cancelled before completion.');
      }
      operation.status = 'failed';
      operation.updatedAt = nowIso(this.now);
      operation.error = coreError.toJSON();
      latestState.operations = latestState.operations.map((candidate) => candidate.operationId === operationId ? operation : candidate);
      await this.saveState(latestState);
      throw coreError;
    }
    this.idempotency.set(input.idempotencyKey, clone(operation));
    plan.appliedOperationId = operationId;
    await this.planStore.save(plan);
    return clone(operation);
  }

  public async getOperationStatus(operationId: string): Promise<OperationRecord> {
    const state = await this.loadState();
    const operation = state.operations.find((candidate) => candidate.operationId === operationId) ?? [...this.idempotency.values()].find((candidate) => candidate.operationId === operationId);
    if (!operation) throw new CoreError('OPERATION_NOT_FOUND', `Operation ${operationId} was not found.`);
    return clone(operation);
  }

  public async cancelOperation(operationId: string): Promise<OperationRecord> {
    const state = await this.loadState();
    const operation = state.operations.find((candidate) => candidate.operationId === operationId);
    if (!operation) throw new CoreError('OPERATION_NOT_FOUND', `Operation ${operationId} was not found.`);
    if (operation.status !== 'queued' && operation.status !== 'running') throw new CoreError('OPERATION_NOT_CANCELLABLE', 'Only queued or running operations can be cancelled.');
    operation.status = 'cancelled';
    operation.updatedAt = nowIso(this.now);
    await this.saveState(state);
    return clone(operation);
  }

  private activationChange(
    state: RuntimeState,
    { action, runtimeId, targetRuntimeId, scope }: Pick<ChangePlan, 'action' | 'runtimeId' | 'targetRuntimeId' | 'scope'>,
    now: () => Date,
  ): Pick<RuntimeState, 'runtimes' | 'pathLease'> {
    if (action === 'runtime.add') return state;
    const runtime = state.runtimes.find((candidate) => candidate.id === runtimeId);
    if (!runtime) throw new CoreError('RUNTIME_NOT_FOUND', `Runtime ${runtimeId} was not found.`);
    let target = runtime;
    if (action === 'switch') {
      if (!targetRuntimeId) throw new CoreError('INVALID_INPUT', 'switch requires targetRuntimeId.');
      const found = state.runtimes.find((candidate) => candidate.id === targetRuntimeId);
      if (!found) throw new CoreError('RUNTIME_NOT_FOUND', `Target runtime ${targetRuntimeId} was not found.`);
      if (found.family !== runtime.family) throw new CoreError('INVALID_INPUT', 'Switch requires runtimes from the same family.');
      target = found;
    }
    if (target.family === 'php' && action !== 'disable') this.rejectAppOwnedPhpShim(target.executablePath);

    const runtimes = updateRuntimeActivation(state.runtimes, action, target);
    const before = state.pathLease;
    if (scope !== 'user') return { runtimes, pathLease: before };

    const active = runtimes.filter((candidate) => candidate.activation === 'active');
    if (active.length === 0) {
      return { runtimes, pathLease: before.enabled ? withoutAppOwnedLease(before, this.appBinPath, now) : before };
    }

    const currentDefault = active.find((candidate) => candidate.id === before.runtimeId);
    const activeFamilyBefore = state.runtimes.filter((candidate) => candidate.family === target.family && candidate.activation === 'active');
    const replacedDefault = before.runtimeId !== null && !currentDefault && activeFamilyBefore.some((candidate) => candidate.id === before.runtimeId);
    const firstUserDefault = (!before.enabled || activeFamilyBefore.length === 0) && !currentDefault;
    const selectsDefault = action === 'switch' || (action === 'enable' && (
      target.family !== 'php' || replacedDefault || firstUserDefault
    ));
    const nextDefaultId = selectsDefault ? target.id : currentDefault?.id ?? null;
    const pathLease = before.enabled && nextDefaultId === before.runtimeId
      ? before
      : withAppOwnedLease(before, this.appBinPath, nextDefaultId, now);
    return { runtimes, pathLease };
  }

  private isAppOwnedPhpShim(path: string): boolean {
    const isCommand = (file: string, bin: string) => /^php(?:\d{2})?\.exe$/i.test(winPath.basename(file))
      && normalizePathEntry(winPath.dirname(file)) === normalizePathEntry(bin);
    return isCommand(path, this.appBinPath)
      || isCommand(this.fileSystem.realPath(path), this.fileSystem.realPath(this.appBinPath));
  }

  private rejectAppOwnedPhpShim(path: string): void {
    if (this.isAppOwnedPhpShim(path)) {
      throw new CoreError('PATH_NOT_ALLOWED', 'The app-owned PHP shim is not an independent runtime.');
    }
  }

  private async readPathLease(): Promise<PathLeaseState> {
    const lease = await this.pathLeaseStore.read();
    return pathLeaseSnapshotForState(lease, lease.path ?? (lease.enabled ? this.appBinPath : null), this.now);
  }

  private async loadState(): Promise<RuntimeState> {
    const loaded = await this.stateStore.load();
    const state = loaded ? clone(loaded) : emptyRuntimeState(this.now);
    state.pathLease = await this.readPathLease();
    return state;
  }

  private async saveState(state: RuntimeState): Promise<void> {
    state.updatedAt = nowIso(this.now);
    await this.stateStore.save(state);
  }
}

export function createCoreService(options: CoreServiceOptions = {}): CoreService {
  return new CoreService(options);
}
