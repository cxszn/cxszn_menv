import { effectScope } from 'vue';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { findDuplicatePhpSite, phpSiteName, phpSitesForProcesses, phpSitesForRuntime, usePhpServer } from './phpServer';
import { TauriRuntimeError } from './tauriRuntimeService';
import type { PhpSite, RuntimeRecord } from '../types/runtime';

const site = {
  serverId: 'server-1', runtimeId: 'runtime-1', version: '8.3.14', executablePath: 'C:\\PHP\\php.exe',
  name: 'Demo', endpoint: 'http://127.0.0.1:8000', docroot: 'C:\\Sites\\demo', logPath: 'server-1.log', port: 8000, pid: 201,
};
const second = {
  ...site, serverId: 'server-2', name: 'API', endpoint: 'http://127.0.0.1:8001',
  docroot: 'C:\\Sites\\api', logPath: 'server-2.log', port: 8001, pid: 202,
};
const input = { runtimeId: site.runtimeId, docroot: site.docroot, host: '127.0.0.1', port: 8000, name: 'Demo' };
const saved: PhpSite = { ...site, id: 'site-1', createdAt: '2026-12-19T01:00:00Z', updatedAt: '2026-12-19T01:00:00Z', bindingRemoved: false };
let dispose: () => void;

function setup() {
  const service = {
    startPhpServer: vi.fn().mockResolvedValueOnce(site).mockResolvedValueOnce(second),
    stopPhpServer: vi.fn().mockResolvedValue(undefined),
    listPhpServers: vi.fn().mockResolvedValue([]),
    openPhpServer: vi.fn().mockResolvedValue(undefined),
    listPhpSites: vi.fn().mockResolvedValue([saved]),
    startSavedPhpSite: vi.fn().mockResolvedValue({ ...site, siteId: saved.id }),
    diagnosePhpSite: vi.fn(),
  };
  const scope = effectScope();
  dispose = () => scope.stop();
  const control = scope.run(() => usePhpServer(service, (error, fallback) => `${fallback} ${String(error)}`))!;
  return { control, service };
}

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
  dispose?.();
  vi.useRealTimers();
});

it('starts two websites with the same PHP and opens and stops only the requested ID', async () => {
  const { control, service } = setup();
  await expect(control.start(input, { version: '8.2.0', path: site.executablePath })).resolves.toBe(site.serverId);
  await expect(control.start({ ...input, docroot: second.docroot, port: second.port }, { version: site.version, path: site.executablePath }))
    .resolves.toBe(second.serverId);
  await control.open(second.serverId);
  await control.stop(site.serverId);
  expect(service.openPhpServer).toHaveBeenCalledWith(second.serverId);
  expect(service.stopPhpServer).toHaveBeenCalledExactlyOnceWith(site.serverId);
  expect(control.sites.value).toMatchObject([{ serverId: site.serverId, phase: 'exited' }, { serverId: second.serverId, phase: 'running', version: second.version }]);
});

it('restores all sites and polls once per batch, retaining an exited site and its log ID', async () => {
  const { control, service } = setup();
  let finishList!: (sites: typeof site[]) => void;
  service.listPhpServers.mockResolvedValueOnce([site, second])
    .mockImplementationOnce(() => new Promise((resolve) => { finishList = resolve; }));
  await control.refresh();
  expect(control.active.value).toMatchObject([site, second]);
  await vi.advanceTimersByTimeAsync(10_000);
  expect(service.listPhpServers).toHaveBeenCalledTimes(2);
  expect(service.listPhpSites).toHaveBeenCalledTimes(1);
  finishList([second]);
  await vi.advanceTimersByTimeAsync(1);
  expect(control.sites.value).toMatchObject([{ serverId: site.serverId, phase: 'exited' }, { serverId: second.serverId, phase: 'running' }]);
  control.clear(site.serverId);
  expect(control.sites.value).toMatchObject([{ serverId: second.serverId }]);
});

it('ignores a late list and open error after the original site is stopped and a new site starts', async () => {
  const { control, service } = setup();
  await control.start(input, { version: site.version, path: site.executablePath });
  let finishList!: (sites: typeof site[]) => void;
  let rejectOpen!: (error: Error) => void;
  service.listPhpServers.mockImplementationOnce(() => new Promise((resolve) => { finishList = resolve; }));
  service.openPhpServer.mockImplementationOnce(() => new Promise((_, reject) => { rejectOpen = reject; }));
  const refresh = control.refresh();
  const opening = control.open(site.serverId);
  await control.stop(site.serverId);
  await control.start(input, { version: site.version, path: site.executablePath });
  finishList([site]);
  rejectOpen(new Error('browser busy'));
  await Promise.all([refresh, opening]);
  expect(control.sites.value).toMatchObject([{ serverId: site.serverId, phase: 'exited', error: '' }, { serverId: second.serverId, phase: 'running', error: '' }]);
});

it('keeps a stop failure on its own site when an earlier browser open fails later', async () => {
  const { control, service } = setup();
  await control.start(input, { version: site.version, path: site.executablePath });
  let rejectOpen!: (error: Error) => void;
  service.openPhpServer.mockImplementationOnce(() => new Promise((_, reject) => { rejectOpen = reject; }));
  service.stopPhpServer.mockRejectedValueOnce(new Error('process busy'));
  const opening = control.open(site.serverId);
  await control.stop(site.serverId);
  rejectOpen(new Error('browser busy'));
  await opening;
  expect(control.sites.value[0]?.error).toContain('process busy');
});

it('keeps a failed launch with its log, and exposes port conflicts without replacing it', async () => {
  const { control, service } = setup();
  service.startPhpServer.mockReset().mockRejectedValueOnce(new TauriRuntimeError({
    code: 'PHP_SERVER_START_FAILED', message: 'startup failed', server_id: site.serverId, next_actions: [], retryable: true,
  })).mockRejectedValueOnce(new TauriRuntimeError({
    code: 'PHP_SERVER_PORT_IN_USE', message: 'occupied', next_actions: [], retryable: true,
  }));
  for (let attempt = 0; attempt < 2; attempt++) {
    await expect(control.start(input, { version: site.version, path: site.executablePath })).resolves.toBe(null);
  }
  expect(control.startError.value).toMatchObject({ code: 'PHP_SERVER_PORT_IN_USE' });
  expect(control.sites.value).toMatchObject([{ phase: 'failed', serverId: site.serverId, name: site.name }]);
});

it('preserves a duplicate server ID for the existing site without creating a failed record', async () => {
  const { control, service } = setup();
  service.startPhpServer.mockReset().mockRejectedValueOnce(new TauriRuntimeError({
    code: 'PHP_SITE_ALREADY_RUNNING', message: 'already running', server_id: site.serverId, next_actions: [], retryable: true,
  }));
  await expect(control.start(input, { version: site.version, path: site.executablePath })).resolves.toBeNull();
  expect(control.startError.value).toMatchObject({ code: 'PHP_SITE_ALREADY_RUNNING', serverId: site.serverId });
  expect(control.sites.value).toEqual([]);
});

it('suggests display names and matches a duplicate by normalized PHP and root paths', () => {
  expect(phpSiteName('C:\\Sites\\Store\\PuBLiC\\')).toBe('Store');
  expect(phpSiteName('C:/Sites/Store/web')).toBe('Store');
  expect(phpSiteName('C:/Sites/Store/index')).toBe('index');
  expect(findDuplicatePhpSite([site, second], 'c:/PHP/php.exe', 'c:/SITES/demo/')).toBe(site);
  expect(findDuplicatePhpSite([site, second], 'c:/PHP/php.exe', 'c:/SITES//./demo/')).toBe(site);
  expect(findDuplicatePhpSite([site, second], 'c:/PHP/php.exe', 'c:/SITES/demo~1/', site.serverId)).toBe(site);
  expect(findDuplicatePhpSite([site, second], 'c:/PHP2/php.exe', 'c:/SITES/demo/')).toBeUndefined();
});

it('labels approved uninstall processes by PID and the executable in the planned directory', () => {
  const others = {
    pid: 999, executable: 'php.exe',
  };
  const reused = { pid: site.pid, executable: 'C:\\OtherPHP\\php.exe' };
  expect(phpSitesForProcesses([site, second], [
    { pid: second.pid, executable: 'php.exe' }, reused, others,
  ], 'c:/php/')).toEqual(new Map([[second.pid, second]]));
});

it('loads saved configuration separately from live processes and retains a stopped site log', async () => {
  const { control, service } = setup();
  await control.refresh();
  expect(control.websites.value).toEqual([saved]);
  expect(control.active.value).toEqual([]);
  await control.startSaved(saved);
  await control.stop(site.serverId);
  expect(service.startSavedPhpSite).toHaveBeenCalledExactlyOnceWith(saved.id);
  expect(control.websites.value).toEqual([saved]);
  expect(control.sites.value).toMatchObject([{ siteId: saved.id, phase: 'exited', serverId: site.serverId, logsAvailable: true }]);
});

it('keeps a saved launch failure even when no process or log was created', async () => {
  const { control, service } = setup();
  service.startSavedPhpSite.mockRejectedValueOnce(new Error('occupied port'));
  await control.startSaved(saved);
  expect(control.sites.value).toMatchObject([{ siteId: saved.id, phase: 'failed', logsAvailable: false }]);
  expect(control.sites.value[0]?.error).toContain('occupied port');
  await control.startSaved(saved);
  expect(control.active.value).toHaveLength(1);
  expect(control.sites.value.filter(({ phase }) => phase === 'failed')).toHaveLength(0);
});

it('serializes each saved site while allowing a different site to start', async () => {
  const { control, service } = setup();
  let finish!: (value: typeof site) => void;
  service.startSavedPhpSite.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }))
    .mockResolvedValueOnce({ ...second, siteId: 'site-2' });
  const pending = control.startSaved(saved);
  await control.startSaved(saved);
  await control.startSaved({ ...saved, id: 'site-2', port: second.port });
  expect(service.startSavedPhpSite).toHaveBeenCalledTimes(2);
  expect(control.busySiteIds.value).toEqual([saved.id]);
  finish({ ...site, siteId: saved.id } as typeof site);
  await pending;
  expect(control.active.value).toHaveLength(2);
});

it('restarts only the chosen saved site and preserves a live process if stopping fails', async () => {
  const { control, service } = setup();
  await control.startSaved(saved);
  service.stopPhpServer.mockRejectedValueOnce(new Error('busy'));
  await control.restart(saved);
  expect(service.startSavedPhpSite).toHaveBeenCalledTimes(1);
  await control.restart(saved);
  expect(service.stopPhpServer).toHaveBeenCalledTimes(2);
  expect(service.startSavedPhpSite).toHaveBeenCalledTimes(2);
});

it('replaces a saved site once for diagnosis and retains its logs through polling and ordinary restart', async () => {
  const { control, service } = setup();
  const original = { ...site, siteId: saved.id };
  const diagnostic = { ...original, serverId: 'diagnostic-1', diagnostic: true };
  await control.refresh();
  await control.startSaved(saved);
  let finishList!: (servers: typeof original[]) => void;
  service.listPhpServers.mockImplementationOnce(() => new Promise((resolve) => { finishList = resolve; }));
  const polling = control.refresh();
  let finishDiagnosis!: (server: typeof diagnostic) => void;
  service.diagnosePhpSite.mockImplementationOnce(() => new Promise((resolve) => { finishDiagnosis = resolve; }));
  const pending = control.diagnose(saved, original.serverId);
  await expect(control.diagnose(saved, original.serverId)).resolves.toBeNull();
  await expect(control.stop(original.serverId)).resolves.toBe(false);
  await control.restart(saved);
  finishDiagnosis(diagnostic);
  await expect(pending).resolves.toBe(diagnostic.serverId);
  finishList([original]);
  await polling;
  await expect(control.diagnose(saved, original.serverId)).resolves.toBeNull();
  expect(service.diagnosePhpSite).toHaveBeenCalledExactlyOnceWith(saved.id, original.serverId);
  expect(service.stopPhpServer).not.toHaveBeenCalled();
  expect(service.startSavedPhpSite).toHaveBeenCalledTimes(1);
  expect(control.active.value).toMatchObject([{ serverId: diagnostic.serverId, diagnostic: true }]);
  expect(control.sites.value[0]).toMatchObject({ serverId: original.serverId, phase: 'exited', logsAvailable: true });

  service.listPhpServers.mockResolvedValueOnce([diagnostic]);
  await control.refresh();
  expect(control.active.value).toMatchObject([{ serverId: diagnostic.serverId, diagnostic: true }]);
  service.startSavedPhpSite.mockResolvedValueOnce({ ...original, serverId: 'ordinary-2' });
  await expect(control.restart(saved)).resolves.toBe('ordinary-2');
  expect(service.stopPhpServer).toHaveBeenCalledExactlyOnceWith(diagnostic.serverId);
  expect(control.active.value).toHaveLength(1);
  expect(control.active.value[0]?.diagnostic).toBeUndefined();
  await control.stop('ordinary-2');
  expect(control.active.value).toEqual([]);
  expect(control.websites.value).toEqual([saved]);
});

it('refreshes a failed diagnostic replacement and keeps the live process and its log controls', async () => {
  const { control, service } = setup();
  await control.startSaved(saved);
  service.diagnosePhpSite.mockRejectedValueOnce(new Error('process busy'));
  service.listPhpServers.mockResolvedValueOnce([{ ...site, siteId: saved.id }]);
  await expect(control.diagnose(saved, site.serverId)).resolves.toBeNull();
  expect(service.listPhpServers).toHaveBeenCalledTimes(1);
  expect(control.startError.value?.message).toContain('process busy');
  expect(control.active.value).toMatchObject([{ serverId: site.serverId, phase: 'running', logsAvailable: true }]);
  expect(control.active.value[0]?.error).toContain('process busy');
  expect(control.sites.value).toHaveLength(1);
});

it('reports the diagnostic startup error and log if the old instance has already stopped', async () => {
  const { control, service } = setup();
  await control.startSaved(saved);
  service.diagnosePhpSite.mockRejectedValueOnce(new TauriRuntimeError({
    code: 'PHP_SERVER_START_FAILED', message: 'diagnostic failed', server_id: 'failed-diagnostic', next_actions: [], retryable: true,
  }));
  await expect(control.diagnose(saved, site.serverId)).resolves.toBeNull();
  expect(control.startError.value).toMatchObject({ code: 'PHP_SERVER_START_FAILED', serverId: 'failed-diagnostic' });
  expect(control.active.value).toEqual([]);
  expect(control.sites.value).toMatchObject([
    { serverId: site.serverId, phase: 'exited', logsAvailable: true },
    { serverId: 'failed-diagnostic', siteId: saved.id, phase: 'failed', logsAvailable: true },
  ]);
  expect(control.websites.value).toEqual([saved]);
});

it('diagnoses a stopped site and ignores an older process returned by a delayed poll', async () => {
  const { control, service } = setup();
  let finishList!: (servers: (typeof site & { siteId: string })[]) => void;
  service.listPhpServers.mockImplementationOnce(() => new Promise((resolve) => { finishList = resolve; }));
  const polling = control.refresh();
  service.diagnosePhpSite.mockResolvedValueOnce({ ...site, siteId: saved.id, diagnostic: true });
  await expect(control.diagnose(saved, null)).resolves.toBe(site.serverId);
  finishList([{ ...second, siteId: saved.id }]);
  await polling;
  expect(service.diagnosePhpSite).toHaveBeenCalledExactlyOnceWith(saved.id, null);
  expect(control.active.value).toMatchObject([{ serverId: site.serverId, diagnostic: true }]);
});

it('still refreshes live processes when reading saved configuration fails, then recovers without losing configuration', async () => {
  const { control, service } = setup();
  service.listPhpServers.mockResolvedValueOnce([site]);
  await control.refresh();
  service.listPhpSites.mockRejectedValueOnce(new Error('database busy'));
  await control.refresh();
  expect(control.active.value).toEqual([]);
  expect(control.websites.value).toEqual([saved]);
  expect(control.statusError.value).toContain('database busy');
  await control.refresh();
  expect(control.statusError.value).toBe('');
});

it('does not let a stale server ID stop a later process for the same saved site', async () => {
  const { control, service } = setup();
  await control.startSaved(saved);
  await control.stop(site.serverId);
  service.startSavedPhpSite.mockResolvedValueOnce({ ...second, siteId: saved.id });
  await control.startSaved(saved);
  await control.stop(site.serverId);
  expect(service.stopPhpServer).toHaveBeenCalledExactlyOnceWith(site.serverId);
  expect(control.active.value).toMatchObject([{ serverId: second.serverId }]);
});

it('locks a saved site during stop so restart cannot race the pending stop', async () => {
  const { control, service } = setup();
  await control.startSaved(saved);
  let finish!: () => void;
  service.stopPhpServer.mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
  const stopping = control.stop(site.serverId);
  await control.restart(saved);
  expect(service.startSavedPhpSite).toHaveBeenCalledTimes(1);
  expect(service.stopPhpServer).toHaveBeenCalledTimes(1);
  finish();
  await stopping;
  expect(control.busySiteIds.value).toEqual([]);
});

it('counts both saved bindings and still-live old bindings once per website', () => {
  const runtime = { id: site.runtimeId, path: site.executablePath } as RuntimeRecord;
  const moved = { ...saved, id: 'moved-site', runtimeId: 'new-php', executablePath: 'C:\\NewPHP\\php.exe' };
  const servers = [
    { ...site, siteId: saved.id, phase: 'running', error: '' },
    { ...second, siteId: moved.id, phase: 'running', error: '' },
  ] as const;
  expect(phpSitesForRuntime([saved, moved], [...servers], runtime).map(({ id }) => id)).toEqual([saved.id, moved.id]);
  expect(phpSitesForRuntime([moved], [], runtime)).toEqual([]);
  const detached = { ...saved, bindingRemoved: true };
  expect(phpSitesForRuntime([detached], [], runtime)).toEqual([]);
  expect(phpSitesForRuntime([detached], [...servers], runtime)[0]).toMatchObject({ serverId: site.serverId });
});
