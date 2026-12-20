import { invoke } from '@tauri-apps/api/core';
import type {
  ActivityEntry,
  EnvironmentSnapshot,
  RuntimeCatalogArtifact,
  RuntimeInstallPlan,
  RuntimeRegistrationPlan,
  RuntimeRecord,
  RuntimeService,
  PhpCommandChange,
  PhpFileChange,
  PhpExtensionBinding,
  PhpExtensionReport,
  PhpHistoryEntry,
  PhpUpgradeBinding,
  PendingPhpCleanup,
  PhpIniProject,
  PhpIniResult,
  PhpIniBackupInfo,
  PhpIniSaveResult,
  PhpServerInfo,
  PhpSite,
  PhpSiteExtensionReport,
  PhpSiteInspection,
  WebServerDiagnostic,
} from '../types/runtime';

type ErrorPayload = { code: string; message: string; retryable: boolean; next_actions: string[]; server_id?: string };

type Envelope<T> = {
  schema_version: string;
  request_id: string;
  ok: boolean;
  result?: T;
  error?: ErrorPayload;
};

/** Error returned by the native application service, including its stable
 * error code and recovery hints. The UI should never have to guess why a
 * PATH/shim operation failed from a generic string alone. */
export class TauriRuntimeError extends Error {
  readonly code: string;
  readonly retryable: boolean;
  readonly nextActions: string[];
  readonly serverId?: string;

  constructor(payload: ErrorPayload) {
    super(payload.message);
    this.name = 'TauriRuntimeError';
    this.code = payload.code;
    this.retryable = payload.retryable;
    this.nextActions = payload.next_actions;
    if (payload.server_id !== undefined) this.serverId = payload.server_id;
  }
}

type RawRuntime = {
  id: string;
  family: 'php' | 'node' | 'mysql' | 'python';
  version: string | null;
  executablePath: string;
  rootPath: string;
  architecture: 'x86' | 'x64' | 'arm64' | 'unknown';
  threadSafety: 'ts' | 'nts' | 'unknown';
  ownership: 'detected-unmanaged' | 'manual' | 'managed';
  availability: RuntimeRecord['availability'];
  activation: RuntimeRecord['activation'];
  health: RuntimeRecord['health'];
  ini: { source: 'unknown' | 'none' | 'explicit'; path: string | null };
  legacy: boolean;
  diagnostics: string[];
  lastCheckedAt: string;
};

type RawOperation = {
  operationId: string;
  action: PhpHistoryEntry['action'] | 'register' | 'enable' | 'disable' | 'switch' | 'backup-ini' | 'set-default' | 'save-ini' | 'save-site' | 'remove-site' | 'manage-php-extension';
  runtimeId: string;
  previousRuntimeId?: string;
  status: 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled';
  updatedAt: string;
  phpCleanup?: Omit<PendingPhpCleanup, 'operationId'>;
};

type RawSnapshot = {
  runtimes: RawRuntime[];
  pathLease: EnvironmentSnapshot['pathLease'];
  operations: RawOperation[];
  updatedAt: string;
  lastScanAt?: string | null;
};

type RawPlan = {
  planId: string;
  planHash: string;
  request: { actor: string; action?: RawOperation['action']; runtimeId?: string | null };
  expiresAtEpochSeconds: number;
  requiresConfirmation: boolean;
  backupSource?: { path: string; sha256: string };
  phpCommands?: PhpCommandChange;
  iniSave?: { targetPath: string; contentSha256: string; project?: PhpIniProject | null };
  phpFiles?: PhpFileChange;
  phpExtension?: PhpExtensionBinding;
  phpUpgrade?: PhpUpgradeBinding;
  phpSite?: { site: PhpSite; serverId: string | null; allowDuplicate: boolean };
};

type RawRegisterPlanResult = { plan: RawPlan; runtime: RawRuntime };

type RawToken = {
  value: string;
  planId: string;
  planHash: string;
  actor: string;
  expiresAtEpochSeconds: number;
};

type RawCatalogArtifact = {
  artifactId?: string;
  artifact_id?: string;
  family?: RuntimeCatalogArtifact['family'];
  runtimeFamily?: RuntimeCatalogArtifact['family'];
  runtime_family?: RuntimeCatalogArtifact['family'];
  version: string;
  architecture?: RuntimeCatalogArtifact['architecture'];
  arch?: 'x86_64' | 'x86' | 'arm64';
  threadSafety?: RuntimeCatalogArtifact['threadSafety'];
  thread_safety?: 'ts' | 'nts' | 'not_applicable';
  lifecycle: RuntimeCatalogArtifact['lifecycle'];
  legacy?: boolean;
  archival?: boolean;
  available?: boolean;
  installed?: boolean;
  officialOnly?: boolean;
  fileName?: string;
  file_name?: string;
  sizeBytes?: number;
  size_bytes?: number;
};

type RawCatalogResult = { artifacts?: RawCatalogArtifact[] } | RawCatalogArtifact[];
type RawRecoveredInstallPlan = { plan: RawPlan; artifact: RawCatalogArtifact };

function mapArchitecture(value: RawCatalogArtifact['architecture'] | RawCatalogArtifact['arch']): RuntimeCatalogArtifact['architecture'] {
  if (value === 'x86_64') return 'x64';
  if (value === 'x64' || value === 'x86' || value === 'arm64') return value;
  return 'unknown';
}

function mapThreadSafety(value: RawCatalogArtifact['threadSafety'] | RawCatalogArtifact['thread_safety']): RuntimeCatalogArtifact['threadSafety'] {
  if (value === 'not_applicable') return 'not-applicable';
  if (value === 'ts' || value === 'nts') return value;
  return 'unknown';
}

function mapCatalogArtifact(raw: RawCatalogArtifact): RuntimeCatalogArtifact {
  const artifactId = raw.artifactId ?? raw.artifact_id;
  const family = raw.family ?? raw.runtimeFamily ?? raw.runtime_family;
  if (!artifactId || !family) throw new Error('CATALOG_INVALID: catalog artifact is missing id or family');
  return {
    artifactId,
    family,
    version: raw.version,
    architecture: mapArchitecture(raw.architecture ?? raw.arch),
    threadSafety: mapThreadSafety(raw.threadSafety ?? raw.thread_safety),
    lifecycle: raw.lifecycle,
    legacy: raw.legacy ?? (raw.lifecycle === 'eol' || raw.lifecycle === 'archival'),
    archival: raw.archival ?? (raw.lifecycle === 'archival' || raw.lifecycle === 'revoked'),
    available: !raw.officialOnly && (raw.available ?? raw.lifecycle !== 'revoked'),
    installed: raw.installed ?? false,
    ...(raw.officialOnly ? { officialOnly: true } : {}),
    ...(raw.fileName ?? raw.file_name ? { fileName: raw.fileName ?? raw.file_name } : {}),
    ...(raw.sizeBytes ?? raw.size_bytes ? { sizeBytes: raw.sizeBytes ?? raw.size_bytes } : {}),
  };
}

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const envelope = await invoke<Envelope<T>>(command, args);
  if (!envelope.ok || envelope.result === undefined) {
    if (envelope.error) throw new TauriRuntimeError(envelope.error);
    throw new Error(`Tauri command failed: ${command}`);
  }
  return envelope.result;
}

const operationLabels: Record<RawOperation['action'], string> = {
  register: '登记',
  install: '安装',
  migrate: '迁移',
  uninstall: '卸载',
  upgrade: '升级',
  rollback: '回退',
  enable: '启用',
  disable: '禁用',
  switch: '切换',
  'backup-ini': '备份配置',
  'save-ini': '保存 php.ini',
  'set-default': '设为默认 php',
  'save-site': '保存网站',
  'remove-site': '移除网站',
  'manage-php-extension': '管理扩展',
};

function activityForOperation(operation: RawOperation, runtime: RuntimeRecord | undefined): ActivityEntry {
  const tone = operation.status === 'succeeded' ? 'success' : operation.status === 'failed' ? 'error' : 'neutral';
  return {
    id: operation.operationId,
    occurredAt: operation.updatedAt,
    title: `${operationLabels[operation.action]} ${runtime ? `${runtime.name} ${runtime.version}` : operation.runtimeId}`,
    detail: `核心操作状态：${operation.status}`,
    tone,
  };
}

export function mapEnvironmentSnapshot(raw: RawSnapshot): EnvironmentSnapshot {
  const operationsByRuntime = new Map(raw.operations
    .filter(({ action }) => action !== 'save-site' && action !== 'remove-site')
    .map((operation) => [operation.runtimeId, operation]));
  const runtimes: RuntimeRecord[] = raw.runtimes.map((runtime) => {
    const operation = operationsByRuntime.get(runtime.id);
    const path = runtime.executablePath || null;
    const ini = runtime.ini.path ? ` · ini ${runtime.ini.path}` : '';
    const diagnostic = runtime.diagnostics[0] ? ` · ${runtime.diagnostics[0]}` : '';
    const detail = runtime.family === 'php'
      ? `${runtime.threadSafety.toUpperCase()}${ini}${diagnostic}`
      : `${runtime.architecture}${diagnostic}`;
    return {
      id: runtime.id,
      family: runtime.family,
      name: runtime.family === 'php' ? 'PHP' : runtime.family,
      version: runtime.version ?? '未知版本',
      availability: runtime.availability,
      activation: runtime.activation,
      health: runtime.health,
      operation: operation?.status ?? 'idle',
      architecture: runtime.architecture,
      path,
      source: runtime.ownership,
      lastCheckedAt: runtime.lastCheckedAt,
      detail,
      eol: runtime.legacy,
      ...(runtime.threadSafety === 'ts' || runtime.threadSafety === 'nts' ? { ts: runtime.threadSafety } : {}),
    };
  });
  const runtimesById = new Map(runtimes.map((runtime) => [runtime.id, runtime]));
  const activities = raw.operations.slice().reverse().map((operation) => activityForOperation(operation, runtimesById.get(operation.runtimeId)));
  const pendingPhpCleanup = raw.operations.flatMap(({ operationId, phpCleanup }) => phpCleanup
    ? [{ operationId, installDirectory: phpCleanup.installDirectory, destinationDirectory: phpCleanup.destinationDirectory,
      ...(phpCleanup.manualRemoval ? { manualRemoval: phpCleanup.manualRemoval } : {}) }]
    : []);
  const phpHistory = raw.operations.flatMap(({ action, status, runtimeId, previousRuntimeId }): PhpHistoryEntry[] => {
    if (status !== 'succeeded') return [];
    if (action !== 'install' && action !== 'migrate' && action !== 'uninstall' && action !== 'upgrade' && action !== 'rollback') return [];
    return [{ action, runtimeId, ...(previousRuntimeId ? { previousRuntimeId } : {}) }];
  });
  return {
    platform: 'windows',
    platformLabel: 'Windows 11 · 当前用户',
    pathLease: {
      enabled: raw.pathLease.enabled,
      runtimeId: raw.pathLease.runtimeId ?? null,
      ...(raw.pathLease.phpCommands ? { phpCommands: raw.pathLease.phpCommands } : {}),
    },
    runtimes,
    activities,
    lastScanAt: raw.lastScanAt || null,
    ...(pendingPhpCleanup.length ? { pendingPhpCleanup } : {}),
    phpHistory,
  };
}

export function createTauriRuntimeService(): RuntimeService {
  const plans = new Map<string, RawPlan>();
  const installPlans = new Map<string, RawPlan>();
  const registerPlans = new Map<string, RawPlan>();
  const iniSavePlans = new Map<string, { plan: RawPlan; content: string }>();
  const filePlans = new Map<string, RawPlan>();
  const upgradePlans = new Map<string, RawPlan>();
  const extensionPlans = new Map<string, { plan: RawPlan; confirmationToken?: RawToken }>();
  const sitePlans = new Map<string, { plan: RawPlan; confirmationToken?: RawToken }>();

  function rememberInstallPlan(plan: RawPlan, artifact: RuntimeCatalogArtifact): RuntimeInstallPlan {
    const installDirectory = plan.phpFiles?.installDirectory;
    if (!installDirectory) throw new Error('安装计划缺少目标目录，请重新生成计划。');
    installPlans.set(plan.planId, plan);
    return { planId: plan.planId, artifact, installDirectory };
  }

  return {
    async getSnapshot() {
      return mapEnvironmentSnapshot(await call<RawSnapshot>('get_environment_state'));
    },

    async scan() {
      return mapEnvironmentSnapshot(await call<RawSnapshot>('scan_installed_runtimes'));
    },

    async planPhpChange(action, runtimeId) {
      const plan = await call<RawPlan>('plan_environment_change', {
        request: {
          action,
          family: 'php',
          runtimeId,
          targetRuntimeId: null,
          idempotencyKey: `desktop-${crypto.randomUUID()}`,
          actor: 'desktop-ui',
        },
      });
      if (!plan.phpCommands?.command) throw new Error('变更计划缺少 PHP 命令信息，请更新应用后重试。');
      plans.set(plan.planId, plan);
      return { planId: plan.planId, phpCommands: plan.phpCommands };
    },

    async applyPhpChange(planId) {
      const plan = plans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const token = await call<RawToken>('issue_confirmation_token', { plan });
      await call('apply_environment_change', { plan, confirmationToken: token });
      plans.delete(planId);
    },

    cancelPhpChange(planId) {
      plans.delete(planId);
    },

    async planPhpFiles(action, runtimeId, manualRemoval) {
      const plan = await call<RawPlan>('plan_php_files', {
        action, runtimeId, idempotencyKey: 'desktop-files-' + crypto.randomUUID(),
        ...(manualRemoval ? { manualRemoval } : {}),
      });
      const { phpFiles, phpCommands } = plan;
      if (!phpFiles?.installDirectory || !Array.isArray(phpFiles.backupPaths)
        || phpFiles.manualRemoval !== manualRemoval
        || (manualRemoval && (plan.request.action !== 'uninstall' || plan.request.runtimeId !== runtimeId
          || phpFiles.destinationDirectory !== null || !Array.isArray(phpFiles.processes)
          || (manualRemoval === 'unregister' && phpFiles.processes.length !== 0)
          || phpFiles.processes.some((process) => !Number.isInteger(process?.pid) || process.pid <= 0
            || typeof process.executable !== 'string' || !process.executable
            || typeof process.createdAt !== 'string' || !/^\d+$/.test(process.createdAt))))
        || (action === 'migrate' && !phpFiles.destinationDirectory)) {
        throw new Error('PHP 文件计划缺少影响范围，请重新生成计划。');
      }
      filePlans.set(plan.planId, plan);
      return { planId: plan.planId, phpFiles, ...(phpCommands ? { phpCommands } : {}) };
    },

    async applyPhpFiles(planId) {
      const plan = filePlans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const confirmationToken = await call<RawToken>('issue_confirmation_token', { plan });
      try {
        await call('apply_php_files', { plan, confirmationToken });
      } catch (error) {
        if (error instanceof TauriRuntimeError && error.code === 'PHP_CLEANUP_REQUIRED') filePlans.delete(planId);
        throw error;
      }
      filePlans.delete(planId);
    },

    cancelPhpFiles(planId) {
      filePlans.delete(planId);
    },

    async retryPhpCleanup(operationId) {
      await call('retry_php_cleanup', { operationId });
    },

    async planPhpUpgrade(runtimeId, artifactId, rollbackRuntimeId) {
      const plan = await call<RawPlan>('plan_php_upgrade', {
        runtimeId, artifactId, rollbackRuntimeId, idempotencyKey: 'desktop-upgrade-' + crypto.randomUUID(),
      });
      const { phpUpgrade, phpCommands } = plan;
      const action = rollbackRuntimeId ? 'rollback' : 'upgrade';
      if (plan.request?.action !== action || !phpUpgrade?.sourceVersion || !phpUpgrade.targetVersion || !phpUpgrade.targetExecutable
        || phpUpgrade.artifactId !== artifactId || typeof phpUpgrade.targetExists !== 'boolean'
        || (action === 'rollback' && !phpUpgrade.targetExists) || typeof phpUpgrade.configIdentity !== 'string'
        || (phpUpgrade.configSource !== null && typeof phpUpgrade.configSource !== 'string')
        || !Array.isArray(phpUpgrade.extensions) || !Array.isArray(phpUpgrade.externalExtensions)) {
        throw new Error('PHP 升级或回退计划缺少影响范围，请重新生成计划。');
      }
      upgradePlans.set(plan.planId, plan);
      return structuredClone({ planId: plan.planId, phpUpgrade, ...(phpCommands ? { phpCommands } : {}) });
    },

    async applyPhpUpgrade(planId) {
      const plan = upgradePlans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const confirmationToken = await call<RawToken>('issue_confirmation_token', { plan });
      await call('apply_php_upgrade', { plan, confirmationToken });
      upgradePlans.delete(planId);
    },

    cancelPhpUpgrade(planId) {
      upgradePlans.delete(planId);
    },

    async listPhpCatalog(refresh) {
      const result = await call<RawCatalogResult>(refresh ? 'refresh_php_catalog' : 'list_php_catalog');
      const artifacts = Array.isArray(result) ? result : result.artifacts ?? [];
      const mapped = artifacts.map(mapCatalogArtifact);
      // An external PHP cannot fulfill the catalog installation, even for an identical build.
      const snapshot = await this.getSnapshot();
      return mapped.map((artifact) => ({
        ...artifact,
        installed: artifact.installed || snapshot.runtimes.some((runtime) => (
          runtime.family === artifact.family
          && runtime.version === artifact.version
          && (artifact.architecture === 'unknown' || runtime.architecture === artifact.architecture)
          && (artifact.family !== 'php' || (
            runtime.source === 'managed' && runtime.availability === 'managed' && runtime.ts === artifact.threadSafety
          ))
        )),
      }));
    },

    async planPhpInstall(artifactId) {
      const catalog = await this.listPhpCatalog();
      const artifact = catalog.find((candidate) => candidate.artifactId === artifactId);
      if (!artifact) throw new Error('CATALOG_ARTIFACT_NOT_FOUND');
      if (!artifact.available || artifact.lifecycle === 'revoked') throw new Error('CATALOG_ARTIFACT_UNAVAILABLE');
      const plan = await call<RawPlan>('plan_php_install', {
        artifactId,
        actor: 'desktop-ui',
        idempotencyKey: `desktop-install-${crypto.randomUUID()}`,
      });
      return rememberInstallPlan(plan, artifact);
    },

    async listPhpInstallPlans() {
      const recovered = await call<RawRecoveredInstallPlan[]>('list_php_install_plans');
      return recovered.map(({ plan, artifact }) => rememberInstallPlan(plan, mapCatalogArtifact(artifact)));
    },

    async applyPhpInstall(planId) {
      const plan = installPlans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const token = await call<RawToken>('issue_confirmation_token', { plan });
      await call('apply_php_install', { plan, confirmationToken: token });
      installPlans.delete(planId);
      return this.getSnapshot();
    },

    async cancelPhpInstall(planId) {
      await call('cancel_php_install', { planId });
      installPlans.delete(planId);
    },

    async planPhpRegister(path): Promise<RuntimeRegistrationPlan> {
      const result = await call<RawRegisterPlanResult>('plan_php_path_registration', {
        path,
        actor: 'desktop-ui',
        idempotencyKey: `desktop-register-${crypto.randomUUID()}`,
      });
      const runtime = mapEnvironmentSnapshot({
        runtimes: [result.runtime],
        pathLease: { enabled: false, runtimeId: null },
        operations: [],
        updatedAt: '',
      }).runtimes[0];
      if (!runtime) throw new Error('RUNTIME_INVALID');
      registerPlans.set(result.plan.planId, result.plan);
      return { planId: result.plan.planId, runtime };
    },

    async applyPhpRegister(planId) {
      const plan = registerPlans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const token = await call<RawToken>('issue_confirmation_token', { plan });
      const snapshot = await call<RawSnapshot>('apply_php_path_registration', { plan, confirmationToken: token });
      registerPlans.delete(planId);
      return mapEnvironmentSnapshot(snapshot);
    },

    cancelPhpRegister(planId) {
      registerPlans.delete(planId);
    },

    async planPhpIniBackup(runtimeId) {
      const snapshot = await this.getSnapshot();
      const runtime = snapshot.runtimes.find((candidate) => candidate.id === runtimeId);
      if (!runtime) throw new Error('RUNTIME_NOT_FOUND');
      const plan = await call<RawPlan>('plan_environment_change', {
        request: {
          action: 'backup-ini',
          family: runtime.family,
          runtimeId: runtime.id,
          targetRuntimeId: null,
          idempotencyKey: `desktop-ini-backup-${crypto.randomUUID()}`,
          actor: 'desktop-ui',
        },
      });
      if (!plan.backupSource?.path || !/^[0-9a-f]{64}$/i.test(plan.backupSource.sha256)) {
        throw new Error('备份计划缺少原文件校验信息，请更新应用并重新生成计划。');
      }
      plans.set(plan.planId, plan);
      return { planId: plan.planId, runtime, sourcePath: plan.backupSource.path, sourceSha256: plan.backupSource.sha256 };
    },

    async applyPhpIniBackup(planId): Promise<PhpIniBackupInfo> {
      const plan = plans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const token = await call<RawToken>('issue_confirmation_token', { plan });
      const info = await call<PhpIniBackupInfo>('apply_php_ini_backup', {
        plan,
        confirmationToken: token,
      });
      plans.delete(planId);
      return info;
    },

    cancelPhpIniBackup(planId) {
      plans.delete(planId);
    },

    async planPhpIniSave(source, content, options) {
      const { project, template } = source;
      const plan = await call<RawPlan>('plan_php_ini_save', {
        runtimeId: source.runtimeId,
        idempotencyKey: `desktop-ini-save-${crypto.randomUUID()}`,
        sourcePath: source.path,
        sourceSha256: source.sourceSha256,
        content,
        ...(options === undefined ? {} : { options }),
        ...(project ? { project } : {}),
        ...(template && content === template.content ? { templateSource: { path: template.path, sha256: template.sha256 } } : {}),
      });
      if (!plan.iniSave?.targetPath) throw new Error('保存计划缺少目标路径，请更新应用并重新生成计划。');
      iniSavePlans.set(plan.planId, { plan, content });
      return { planId: plan.planId, targetPath: plan.iniSave.targetPath };
    },

    async applyPhpIniSave(planId) {
      const entry = iniSavePlans.get(planId);
      if (!entry) throw new Error('PLAN_REQUIRED');
      const { plan, content } = entry;
      const confirmationToken = await call<RawToken>('issue_confirmation_token', { plan });
      const result = await call<PhpIniSaveResult>('apply_php_ini_save', { plan, confirmationToken, content });
      iniSavePlans.delete(planId);
      return result;
    },

    cancelPhpIniSave(planId) {
      iniSavePlans.delete(planId);
    },

    async readPhpIni(runtimeId, project) {
      return call<PhpIniResult>('read_php_ini', project ? { runtimeId, project } : { runtimeId });
    },

    async listPhpExtensions(runtimeId, checkLoaded, project = null) {
      return call<PhpExtensionReport>('list_php_extensions', { runtimeId, checkLoaded, project });
    },

    async planPhpExtension(runtimeId, action, artifactId, externalConfirmed) {
      const plan = await call<RawPlan>('plan_php_extension', {
        runtimeId, action, artifactId, externalConfirmed, idempotencyKey: 'desktop-extension-' + crypto.randomUUID(),
      });
      const { phpExtension } = plan;
      if (!plan.planId || plan.request?.action !== 'manage-php-extension' || plan.request.runtimeId !== runtimeId
        || phpExtension?.action !== action || phpExtension.artifactId !== artifactId
        || !phpExtension.name || !phpExtension.version || !phpExtension.dllPath || !phpExtension.phpBuild
        || !phpExtension.sourceIdentity || !phpExtension.sha256 || !Number.isSafeInteger(phpExtension.size) || phpExtension.size < 0
        || (phpExtension.previousVersion !== null && typeof phpExtension.previousVersion !== 'string')
        || typeof phpExtension.manual !== 'boolean' || (phpExtension.manual && !externalConfirmed)) {
        throw new Error('PHP 扩展计划缺少影响范围，请重新生成计划。');
      }
      extensionPlans.set(plan.planId, { plan });
      return structuredClone({ planId: plan.planId, phpExtension });
    },

    async applyPhpExtension(planId) {
      const entry = extensionPlans.get(planId);
      if (!entry) throw new Error('PLAN_REQUIRED');
      const { plan } = entry;
      // Reuse approval if the native operation committed before the response was lost.
      const confirmationToken = entry.confirmationToken ?? await call<RawToken>('issue_confirmation_token', { plan });
      entry.confirmationToken = confirmationToken;
      const receipt = await call<{ status: RawOperation['status'] }>('apply_php_extension', { plan, confirmationToken });
      if (receipt.status !== 'succeeded') throw new Error('PHP 扩展操作未完成。');
      extensionPlans.delete(planId);
    },

    async openPhpIniDirectory(runtimeId) {
      await call('open_php_ini_directory', { runtimeId });
    },

    async choosePhpDocroot() {
      return call<string | null>('choose_php_docroot');
    },

    async choosePhpSiteIni() {
      return call<string | null>('choose_php_site_ini');
    },

    async inspectPhpSiteProject(input) {
      return call<PhpSiteInspection>('inspect_php_site_project', { input });
    },

    async checkPhpSiteExtensions(input) {
      return call<PhpSiteExtensionReport>('check_php_site_extensions', { input });
    },

    async listPhpSites() {
      return call<PhpSite[]>('list_php_sites');
    },

    async planPhpSite(draft, siteId) {
      const plan = await call<RawPlan>('plan_php_site', { draft, siteId, idempotencyKey: `desktop-${crypto.randomUUID()}` });
      const binding = plan.phpSite;
      if (!binding?.site?.id || plan.request?.action !== (draft ? 'save-site' : 'remove-site')) {
        throw new Error('网站计划缺少变更信息，请重新生成计划。');
      }
      sitePlans.set(plan.planId, { plan });
      return structuredClone({ planId: plan.planId, site: binding.site, serverId: binding.serverId ?? null });
    },

    async applyPhpSite(planId) {
      const entry = sitePlans.get(planId);
      if (!entry) throw new Error('PLAN_REQUIRED');
      const { plan } = entry;
      // The native operation may have committed before its response was lost.
      const confirmationToken = entry.confirmationToken ?? await call<RawToken>('issue_confirmation_token', { plan });
      entry.confirmationToken = confirmationToken;
      await call('apply_php_site', { plan, confirmationToken });
      sitePlans.delete(planId);
    },

    cancelPhpSite(planId) {
      sitePlans.delete(planId);
    },

    async startSavedPhpSite(siteId) {
      return call<PhpServerInfo>('start_php_site', { siteId });
    },

    async diagnosePhpSite(siteId, expectedServerId) {
      return call<PhpServerInfo>('diagnose_php_site', { siteId, expectedServerId });
    },

    async openPhpSiteDirectory(siteId) {
      await call('open_php_site_directory', { siteId });
    },

    async startPhpServer(input): Promise<PhpServerInfo> {
      return call<PhpServerInfo>('php_server_start', { request: input });
    },

    async stopPhpServer(serverId: string): Promise<void> {
      await call('php_server_stop', { serverId });
    },

    async getCurrentPhpServer() {
      return call<PhpServerInfo | null>('get_current_php_server');
    },

    async listPhpServers() {
      return call<PhpServerInfo[]>('list_php_servers');
    },

    async suggestPhpServerPort(excludeSiteId) {
      return call<number>('suggest_php_server_port', excludeSiteId === undefined ? undefined : { excludeSiteId });
    },

    async getPhpServerStatus(serverId: string): Promise<boolean> {
      return call<boolean>('php_server_status', { serverId });
    },

    async openPhpServer(serverId) {
      await call<null>('open_php_server', { serverId });
    },

    async readPhpServerLog(serverId) {
      return call<string>('read_php_server_log', { serverId });
    },

    async diagnoseWebServers(): Promise<WebServerDiagnostic[]> {
      return call<WebServerDiagnostic[]>('diagnose_web_servers');
    },
  };
}

export { call as callNative, isTauriRuntime };
