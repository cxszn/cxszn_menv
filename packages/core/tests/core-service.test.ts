import { describe, expect, it } from 'vitest';
import {
  CoreError,
  CoreService,
  InMemoryPlanStore,
  InMemoryPathLeaseStore,
  InMemoryStateStore,
  createPathLeaseState,
  emptyRuntimeState,
  type CoreServiceOptions,
  type EnvironmentChangeInput,
  type FileSystemProbe,
  type PathLeaseState,
  type PathLeaseStore,
  type ProcessProbe,
} from '../src/index.js';

const executablePath = 'C:\\Tools\\PHP\\php-8.3\\php.exe';

function fsProbe(): FileSystemProbe {
  return {
    exists: () => true,
    isFile: () => true,
    realPath: (value) => value,
    isReparsePoint: () => false,
  };
}

function processProbe(): ProcessProbe {
  return {
    run: async () => ({ exitCode: 0, stdout: 'PHP 8.3.12 (cli) (NTS Visual C++ 2022 x64)\n', stderr: '' }),
  };
}

class BlockingPathLeaseStore implements PathLeaseStore {
  private state: PathLeaseState;
  private entered: Promise<void>;
  private released: Promise<void>;
  private resolveEntered!: () => void;
  private resolveReleased!: () => void;
  private blockNextWrite = true;

  public constructor(initial = createPathLeaseState(null, [], false, null, null)) {
    this.state = initial;
    this.entered = new Promise<void>((resolve) => { this.resolveEntered = resolve; });
    this.released = new Promise<void>((resolve) => { this.resolveReleased = resolve; });
  }

  public async read(): Promise<PathLeaseState> {
    return structuredClone(this.state);
  }

  public async write(next: PathLeaseState, expectedHash: string): Promise<PathLeaseState> {
    if (this.state.hash !== expectedHash) throw new CoreError('PATH_CONFLICT', 'path changed');
    if (this.blockNextWrite) {
      this.blockNextWrite = false;
      this.resolveEntered();
      await this.released;
    }
    this.state = structuredClone(next);
    return structuredClone(this.state);
  }

  public waitUntilWriteStarts(): Promise<void> {
    return this.entered;
  }

  public release(): void {
    this.resolveReleased();
  }
}

const appBinPath = 'C:\\Users\\demo\\AppData\\Local\\cxszn-menv\\bin';

function service(options: CoreServiceOptions = {}) {
  return new CoreService({
    stateStore: new InMemoryStateStore(),
    pathLeaseStore: new InMemoryPathLeaseStore(),
    fileSystem: fsProbe(),
    processProbe: processProbe(),
    scannerPaths: [executablePath],
    appBinPath,
    ...options,
  });
}

async function apply(core: CoreService, input: EnvironmentChangeInput) {
  const plan = await core.planEnvironmentChange(input);
  const confirmationToken = await core.confirmPlan(plan.planId, 'test-user');
  await core.applyEnvironmentChange({ planId: plan.planId, confirmationToken, idempotencyKey: plan.planId });
  const state = await core.getEnvironmentState();
  expect(state.pathLease).toEqual(plan.pathAfter);
  return state;
}

async function phpFixtures(options: CoreServiceOptions = {}) {
  const paths = [executablePath, 'C:\\Other\\php.exe', `${appBinPath}-extra\\php.exe`];
  const core = service({
    scannerPaths: paths,
    processProbe: {
      run: async (path) => ({ exitCode: 0, stdout: `PHP ${path === paths[2] ? '8.4.3' : '8.3.12'} (cli) (NTS x64)\n`, stderr: '' }),
    },
    ...options,
  });
  const [first, alternate, nextMinor] = (await core.scanInstalledRuntimes()).runtimes;
  if (!first || !alternate || !nextMinor) throw new Error('expected three PHP runtimes');
  return { core, first, alternate, nextMinor };
}

describe('CoreService runtime lifecycle', () => {
  it('preserves different PHP minor lines and transfers the default when replacing its installation', async () => {
    const { core, first, alternate, nextMinor } = await phpFixtures();
    await apply(core, { action: 'enable', runtimeId: first.id });
    const twoMinors = await apply(core, { action: 'enable', runtimeId: nextMinor.id });
    const replaced = await apply(core, { action: 'enable', runtimeId: alternate.id });

    expect(twoMinors.pathLease).toMatchObject({ enabled: true, runtimeId: first.id });
    expect(replaced.runtimes.filter((runtime) => runtime.activation === 'active').map((runtime) => runtime.id))
      .toEqual([alternate.id, nextMinor.id]);
    expect(replaced.pathLease).toMatchObject({ enabled: true, runtimeId: alternate.id });
  });

  it('keeps enabled minor lines with no default until a switch explicitly selects one', async () => {
    const { core, first, nextMinor } = await phpFixtures();
    await apply(core, { action: 'enable', runtimeId: first.id });
    await apply(core, { action: 'enable', runtimeId: nextMinor.id });
    const disabled = await apply(core, { action: 'disable', runtimeId: first.id });
    const reenabled = await apply(core, { action: 'enable', runtimeId: first.id });
    const switched = await apply(core, { action: 'switch', runtimeId: first.id, targetRuntimeId: nextMinor.id });
    const nonDefaultDisabled = await apply(core, { action: 'disable', runtimeId: first.id });
    const lastDisabled = await apply(core, { action: 'disable', runtimeId: nextMinor.id });

    expect(disabled.pathLease).toMatchObject({ enabled: true, runtimeId: null, entries: [appBinPath] });
    expect(disabled.runtimes.find((runtime) => runtime.id === nextMinor.id)?.activation).toBe('active');
    expect(reenabled.pathLease.runtimeId).toBeNull();
    expect(switched.pathLease.runtimeId).toBe(nextMinor.id);
    expect(switched.runtimes.find((runtime) => runtime.id === first.id)?.activation).toBe('active');
    expect(nonDefaultDisabled.pathLease).toEqual(switched.pathLease);
    expect(lastDisabled.pathLease).toMatchObject({ enabled: false, runtimeId: null, entries: [] });
  });

  it('switches PHP minor lines without disabling an active runtime from another family', async () => {
    const { first, nextMinor } = await phpFixtures();
    const node = { ...first, id: 'node-22', family: 'node', version: '22.15.0', activation: 'active' } as const;
    const core = service({ stateStore: new InMemoryStateStore({ ...emptyRuntimeState(), runtimes: [first, nextMinor, node] }) });
    await apply(core, { action: 'enable', runtimeId: first.id });
    const switched = await apply(core, { action: 'switch', runtimeId: first.id, targetRuntimeId: nextMinor.id });

    expect(switched.runtimes.filter((runtime) => runtime.activation === 'active').map((runtime) => runtime.id))
      .toEqual([first.id, nextMinor.id, node.id]);
    await expect(core.planEnvironmentChange({ action: 'switch', runtimeId: first.id, targetRuntimeId: node.id }))
      .rejects.toMatchObject({ code: 'INVALID_INPUT' });
  });

  it('requires a new plan if a persisted activation preview selects the wrong default', async () => {
    const planStore = new InMemoryPlanStore();
    const { core, first, nextMinor } = await phpFixtures({ planStore });
    await apply(core, { action: 'enable', runtimeId: first.id });
    const plan = await core.planEnvironmentChange({ action: 'enable', runtimeId: nextMinor.id });
    const persisted = await planStore.get(plan.planId);
    if (!persisted) throw new Error('expected stored plan');
    persisted.pathAfter.runtimeId = nextMinor.id;
    await planStore.save(persisted);
    const confirmationToken = await core.confirmPlan(plan.planId, 'test-user');

    await expect(core.applyEnvironmentChange({ planId: plan.planId, confirmationToken, idempotencyKey: 'old-preview' }))
      .rejects.toMatchObject({ code: 'PLAN_STALE' });
    expect((await core.getEnvironmentState()).pathLease.runtimeId).toBe(first.id);
  });

  it('keeps detected PHP activation through rescans and same-path registration', async () => {
    let missingPath: string | undefined;
    const fileSystem = { ...fsProbe(), exists: (path: string) => path !== missingPath };
    const { core, first, nextMinor } = await phpFixtures({ fileSystem });
    await apply(core, { action: 'enable', runtimeId: first.id });
    await apply(core, { action: 'enable', runtimeId: nextMinor.id });
    missingPath = nextMinor.executablePath;
    const scanned = await core.scanInstalledRuntimes();
    const registered = await apply(core, { action: 'runtime.add', path: first.executablePath });

    expect(scanned.runtimes.find((runtime) => runtime.id === first.id)).toMatchObject({ activation: 'active', ownership: 'detected-unmanaged' });
    expect(scanned.runtimes.find((runtime) => runtime.id === nextMinor.id)?.activation).toBe('active');
    expect(registered.runtimes.find((runtime) => runtime.id === first.id)).toMatchObject({ activation: 'active', ownership: 'manual' });
    expect(registered.pathLease.runtimeId).toBe(first.id);
  });

  it('leaves the simulated user lease unchanged for process-only changes', async () => {
    const { core, first } = await phpFixtures();
    const processState = await apply(core, { action: 'enable', runtimeId: first.id, scope: 'process' });
    const userState = await apply(core, { action: 'enable', runtimeId: first.id });

    expect(processState.pathLease).toMatchObject({ enabled: false, runtimeId: null });
    expect(userState.pathLease).toMatchObject({ enabled: true, runtimeId: first.id });
  });

  it.each(['php.exe', 'PHP83.exe'])('excludes the app-owned %s and refuses old shim records as activation targets', async (name) => {
    const { first } = await phpFixtures();
    const shim = { ...first, id: 'legacy-shim-id', executablePath: `${appBinPath}\\${name}` };
    const alias = 'C:\\Link\\php.exe';
    const neighbor = `${appBinPath}-extra\\php.exe`;
    const probed: string[] = [];
    const core = service({
      stateStore: new InMemoryStateStore({ ...emptyRuntimeState(), runtimes: [first, shim] }),
      scannerPaths: [shim.executablePath, alias, neighbor],
      fileSystem: { ...fsProbe(), realPath: (path) => path === alias ? shim.executablePath : path },
      processProbe: { run: async (path) => { probed.push(path); return processProbe().run(path, []); } },
    });

    await expect(core.planEnvironmentChange({ action: 'enable', runtimeId: shim.id })).rejects.toMatchObject({ code: 'PATH_NOT_ALLOWED' });
    await expect(core.planEnvironmentChange({ action: 'switch', runtimeId: first.id, targetRuntimeId: shim.id })).rejects.toMatchObject({ code: 'PATH_NOT_ALLOWED' });
    const scanned = await core.scanInstalledRuntimes();
    expect(scanned.runtimes.map((runtime) => runtime.executablePath)).toEqual([neighbor]);
    expect(probed).toContain(neighbor);
    expect(probed).not.toContain(shim.executablePath);
  });

  it('restores the default if a switch is cancelled with unchanged PATH entries', async () => {
    const { first, nextMinor } = await phpFixtures();
    const pathLease = createPathLeaseState(appBinPath, [appBinPath], true, first.id);
    const pathLeaseStore = new BlockingPathLeaseStore(pathLease);
    const core = service({ pathLeaseStore, stateStore: new InMemoryStateStore({
      ...emptyRuntimeState(),
      runtimes: [{ ...first, activation: 'active' }, nextMinor],
    }) });
    const plan = await core.planEnvironmentChange({ action: 'switch', runtimeId: first.id, targetRuntimeId: nextMinor.id });
    const confirmationToken = await core.confirmPlan(plan.planId, 'test-user');
    const applying = core.applyEnvironmentChange({ planId: plan.planId, confirmationToken, idempotencyKey: 'cancel-switch' });

    await pathLeaseStore.waitUntilWriteStarts();
    const [operation] = (await core.getEnvironmentState()).operations;
    if (!operation) throw new Error('expected running operation');
    await core.cancelOperation(operation.operationId);
    pathLeaseStore.release();

    await expect(applying).rejects.toMatchObject({ code: 'OPERATION_CANCELLED' });
    expect((await core.getEnvironmentState()).pathLease).toEqual(pathLease);
  });

  it('discovers PHP as disabled and preserves ownership boundaries', async () => {
    const core = service();
    const state = await core.scanInstalledRuntimes();

    expect(state.runtimes).toHaveLength(1);
    expect(state.runtimes[0]).toMatchObject({
      family: 'php',
      availability: 'detected-unmanaged',
      ownership: 'detected-unmanaged',
      activation: 'disabled',
    });
  });

  it('requires a confirmation token before applying a planned activation', async () => {
    const core = service();
    const state = await core.scanInstalledRuntimes();
    const runtime = state.runtimes[0];
    if (!runtime) throw new Error('expected runtime');

    const plan = await core.planEnvironmentChange({
      action: 'enable',
      runtimeId: runtime.id,
      scope: 'user',
    });

    await expect(
      core.applyEnvironmentChange({ planId: plan.planId, idempotencyKey: 'activate-1' }),
    ).rejects.toMatchObject({ code: 'CONFIRMATION_REQUIRED' });
  });

  it('applies a confirmed user lease without touching real registry state', async () => {
    const core = service();
    const state = await core.scanInstalledRuntimes();
    const runtime = state.runtimes[0];
    if (!runtime) throw new Error('expected runtime');

    const plan = await core.planEnvironmentChange({ action: 'enable', runtimeId: runtime.id, scope: 'user' });
    const token = await core.confirmPlan(plan.planId, 'test-user');
    const operation = await core.applyEnvironmentChange({
      planId: plan.planId,
      confirmationToken: token,
      idempotencyKey: 'activate-2',
      actor: 'test-user',
    });

    expect(operation).toMatchObject({ status: 'succeeded', operationId: expect.any(String) });
    const nextState = await core.getEnvironmentState();
    expect(nextState.runtimes[0]).toMatchObject({ activation: 'active' });
    expect(nextState.pathLease).toMatchObject({ enabled: true, path: 'C:\\Users\\demo\\AppData\\Local\\cxszn-menv\\bin' });
  });

  it('is idempotent when the same key is retried', async () => {
    const core = service();
    const state = await core.scanInstalledRuntimes();
    const runtime = state.runtimes[0];
    if (!runtime) throw new Error('expected runtime');
    const plan = await core.planEnvironmentChange({ action: 'enable', runtimeId: runtime.id, scope: 'user' });
    const token = await core.confirmPlan(plan.planId, 'test-user');
    const input = { planId: plan.planId, confirmationToken: token, idempotencyKey: 'activate-3', actor: 'test-user' };

    const first = await core.applyEnvironmentChange(input);
    const second = await core.applyEnvironmentChange(input);

    expect(second).toEqual(first);
    expect((await core.getEnvironmentState()).operations).toHaveLength(1);
  });

  it('disabling removes only the app-owned lease and keeps runtime files intact', async () => {
    const core = service();
    const state = await core.scanInstalledRuntimes();
    const runtime = state.runtimes[0];
    if (!runtime) throw new Error('expected runtime');
    const enable = await core.planEnvironmentChange({ action: 'enable', runtimeId: runtime.id, scope: 'user' });
    const token = await core.confirmPlan(enable.planId, 'test-user');
    await core.applyEnvironmentChange({ planId: enable.planId, confirmationToken: token, idempotencyKey: 'activate-4' });

    const disable = await core.planEnvironmentChange({ action: 'disable', runtimeId: runtime.id, scope: 'user' });
    const disableToken = await core.confirmPlan(disable.planId, 'test-user');
    await core.applyEnvironmentChange({ planId: disable.planId, confirmationToken: disableToken, idempotencyKey: 'disable-1' });

    expect((await core.getEnvironmentState()).runtimes[0]).toMatchObject({ activation: 'disabled' });
    expect((await core.getEnvironmentState()).pathLease).toMatchObject({ enabled: false });
  });

  it('rejects an unknown runtime and a stale plan hash', async () => {
    const core = service();
    await expect(core.planEnvironmentChange({ action: 'enable', runtimeId: 'missing', scope: 'user' })).rejects.toMatchObject({
      code: 'RUNTIME_NOT_FOUND',
    });

    const state = await core.scanInstalledRuntimes();
    const runtime = state.runtimes[0];
    if (!runtime) throw new Error('expected runtime');
    const plan = await core.planEnvironmentChange({ action: 'enable', runtimeId: runtime.id, scope: 'user' });
    const token = await core.confirmPlan(plan.planId, 'test-user');
    await expect(
      core.applyEnvironmentChange({ planId: plan.planId, planHash: 'stale', confirmationToken: token, idempotencyKey: 'stale-1' }),
    ).rejects.toMatchObject({ code: 'PLAN_STALE' });
  });

  it('fails closed when a non-PHP family is requested for path verification', async () => {
    const core = service();
    await expect(core.verifyRuntimePath(executablePath, 'python')).rejects.toMatchObject({
      code: 'UNSUPPORTED_RUNTIME',
    });
  });

  it('plans and applies manual registration without copying or enabling the external runtime', async () => {
    const core = service();
    const plan = await core.planEnvironmentChange({ action: 'runtime.add', path: executablePath });

    expect(plan).toMatchObject({
      action: 'runtime.add',
      runtimePath: executablePath,
      runtimeSnapshot: expect.objectContaining({ ownership: 'manual', activation: 'disabled' }),
      requiresConfirmation: true,
    });
    const token = await core.confirmPlan(plan.planId, 'test-user');
    await core.applyEnvironmentChange({ planId: plan.planId, confirmationToken: token, idempotencyKey: 'manual-1' });

    expect((await core.getEnvironmentState()).runtimes[0]).toMatchObject({ ownership: 'manual', availability: 'manual', activation: 'disabled' });
  });

  it('can confirm and apply a plan from another service instance sharing stores', async () => {
    const stateStore = new InMemoryStateStore();
    const planStore = new InMemoryPlanStore();
    const first = new CoreService({ stateStore, planStore, pathLeaseStore: new InMemoryPathLeaseStore(), fileSystem: fsProbe(), processProbe: processProbe(), scannerPaths: [executablePath], appBinPath: 'C:\\Users\\demo\\AppData\\Local\\cxszn-menv\\bin' });
    await first.scanInstalledRuntimes();
    const runtime = (await first.getEnvironmentState()).runtimes[0];
    if (!runtime) throw new Error('expected runtime');
    const plan = await first.planEnvironmentChange({ action: 'enable', runtimeId: runtime.id });
    const token = await first.confirmPlan(plan.planId, 'test-user');

    const second = new CoreService({ stateStore, planStore, pathLeaseStore: new InMemoryPathLeaseStore(), fileSystem: fsProbe(), processProbe: processProbe(), scannerPaths: [executablePath], appBinPath: 'C:\\Users\\demo\\AppData\\Local\\cxszn-menv\\bin' });
    const operation = await second.applyEnvironmentChange({ planId: plan.planId, confirmationToken: token, idempotencyKey: 'cross-process-1' });

    expect(operation.status).toBe('succeeded');
  });

  it('persists running state and rolls PATH back when a concurrent operation is cancelled', async () => {
    const pathLeaseStore = new BlockingPathLeaseStore();
    const core = new CoreService({
      stateStore: new InMemoryStateStore(),
      pathLeaseStore,
      fileSystem: fsProbe(),
      processProbe: processProbe(),
      scannerPaths: [executablePath],
      appBinPath: 'C:\\Users\\demo\\AppData\\Local\\cxszn-menv\\bin',
    });
    const runtime = (await core.scanInstalledRuntimes()).runtimes[0];
    if (!runtime) throw new Error('expected runtime');
    const plan = await core.planEnvironmentChange({ action: 'enable', runtimeId: runtime.id, scope: 'user' });
    const token = await core.confirmPlan(plan.planId, 'test-user');

    const applying = core.applyEnvironmentChange({
      planId: plan.planId,
      confirmationToken: token,
      idempotencyKey: 'cancel-running-1',
    });
    await pathLeaseStore.waitUntilWriteStarts();
    const running = (await core.getEnvironmentState()).operations[0];
    if (!running) throw new Error('expected running operation');
    expect(running.status).toBe('running');
    await expect(core.cancelOperation(running.operationId)).resolves.toMatchObject({ status: 'cancelled' });
    pathLeaseStore.release();
    await expect(applying).rejects.toMatchObject({ code: 'OPERATION_CANCELLED' });
    expect((await core.getEnvironmentState()).operations[0]?.status).toBe('cancelled');
    expect((await core.getEnvironmentState()).pathLease.enabled).toBe(false);
  });
});
