import { computed, onScopeDispose, ref, shallowRef } from 'vue';
import type { PhpFileProcess, PhpServerInfo, PhpSite, RuntimeRecord, RuntimeService } from '../types/runtime';
import { phpSiteName, phpSitePathKey } from './phpSiteFields';
import { TauriRuntimeError } from './tauriRuntimeService';

export { phpSiteName };

export type PhpServerState = Omit<PhpServerInfo, 'logPath' | 'pid'> & {
  phase: 'running' | 'stopping' | 'exited' | 'failed';
  pid?: number;
  error: string;
  opening?: boolean;
  opened?: boolean;
  logsAvailable?: boolean;
};

export type PhpServerStartError = { message: string; code?: string; serverId?: string };
type StartInput = Parameters<RuntimeService['startPhpServer']>[0];

export function matchesPhpSiteRuntime(site: Pick<PhpServerInfo, 'runtimeId' | 'executablePath'>, runtime: RuntimeRecord) {
  return site.runtimeId === runtime.id && runtime.path !== null
    && phpSitePathKey(site.executablePath) === phpSitePathKey(runtime.path);
}

export function savedPhpSitesForRuntime(websites: PhpSite[], runtime: RuntimeRecord) {
  return websites.filter((site) => !site.bindingRemoved && matchesPhpSiteRuntime(site, runtime));
}

export function phpSitesForRuntime(websites: PhpSite[], servers: PhpServerState[], runtime: RuntimeRecord) {
  const saved = savedPhpSitesForRuntime(websites, runtime);
  const ids = new Set(saved.map(({ id }) => id));
  const live = servers.filter((site) => (site.phase === 'running' || site.phase === 'stopping')
    && matchesPhpSiteRuntime(site, runtime) && (!site.siteId || !ids.has(site.siteId)))
    .map((site) => ({ ...site, id: site.siteId ?? `session:${site.serverId}` }));
  return [...saved, ...live];
}

export function findDuplicatePhpSite<T extends Pick<PhpServerInfo, 'serverId' | 'executablePath' | 'docroot'>>(
  sites: T[], executablePath: string, docroot: string, confirmedId?: string,
) {
  return (confirmedId ? sites.find(({ serverId }) => serverId === confirmedId) : undefined)
    ?? sites.find((site) => phpSitePathKey(site.executablePath) === phpSitePathKey(executablePath)
      && phpSitePathKey(site.docroot) === phpSitePathKey(docroot));
}

export function phpSitesForProcesses<T extends Pick<PhpServerState, 'pid' | 'executablePath'>>(
  sites: T[], processes: Pick<PhpFileProcess, 'pid' | 'executable'>[], installDirectory: string,
) {
  const directory = phpSitePathKey(installDirectory);
  const approved = new Map(processes.map(({ pid, executable }) => [
    pid, phpSitePathKey(/[\\/]/.test(executable) ? executable : directory + '\\' + executable),
  ]));
  return new Map(sites.flatMap((site) => site.pid !== undefined
    && approved.get(site.pid) === phpSitePathKey(site.executablePath) ? [[site.pid, site] as const] : []));
}

export function usePhpServer(
  service: Pick<RuntimeService, 'startPhpServer' | 'startSavedPhpSite' | 'diagnosePhpSite' | 'stopPhpServer' | 'openPhpServer' | 'listPhpServers' | 'listPhpSites'>,
  describeError: (error: unknown, fallback: string) => string,
) {
  const sites = shallowRef<PhpServerState[]>([]);
  const websites = shallowRef<PhpSite[]>([]);
  const active = computed(() => sites.value.filter(({ phase }) => phase === 'running' || phase === 'stopping'));
  const starting = ref(false);
  const busySiteIds = shallowRef<string[]>([]);
  const refreshing = ref(false);
  const startError = shallowRef<PhpServerStartError | null>(null);
  const statusError = ref('');
  const seen = new Set<string>();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let refreshRequest: Promise<void> | undefined;
  let disposed = false;

  onScopeDispose(() => {
    disposed = true;
    clearTimeout(timer);
  });

  function scheduleStatus() {
    clearTimeout(timer);
    if (active.value.length && !refreshRequest && !disposed) {
      timer = setTimeout(() => void refresh(false, !statusError.value), 2000);
    }
  }

  function update(site: PhpServerState, changes: Partial<PhpServerState>) {
    const replacement = { ...site, ...changes };
    sites.value = sites.value.map((current) => current === site ? replacement : current);
    return replacement;
  }

  function addActive(server: PhpServerInfo) {
    if (seen.has(server.serverId)) return;
    seen.add(server.serverId);
    sites.value = [...sites.value.filter((site) => !server.siteId || site.siteId !== server.siteId || site.phase !== 'failed'),
      { ...server, phase: 'running', error: '', logsAvailable: true }];
  }

  async function readSites(processesOnly: boolean) {
    const checked = new Set(active.value.map(({ serverId }) => serverId));
    // Project diagnostics traverse the filesystem. Poll the live processes only.
    const [running, saved] = await Promise.allSettled([service.listPhpServers(), processesOnly ? undefined : service.listPhpSites()]);
    if (disposed) return;
    const errors: string[] = [];
    if (saved.status === 'rejected') errors.push(describeError(saved.reason, '无法读取已保存的网站配置'));
    else if (saved.value) websites.value = saved.value;
    if (running.status === 'fulfilled') {
      const live = new Set(running.value.map(({ serverId }) => serverId));
      sites.value = sites.value.map((site) => site.phase === 'running' && checked.has(site.serverId) && !live.has(site.serverId)
        ? { ...site, phase: 'exited', error: '网站进程已退出，详见日志。', opening: false }
        : site);
      // A delayed list can still contain the instance replaced by diagnosis.
      const changedSites = new Set(active.value.filter(({ diagnostic, serverId }) => diagnostic && !checked.has(serverId)).map(({ siteId }) => siteId));
      running.value.filter(({ siteId }) => !siteId || !changedSites.has(siteId)).forEach(addActive);
    } else errors.push(describeError(running.reason, '无法读取本地网站状态'));
    statusError.value = errors.join('；');
  }

  async function refresh(afterPending = false, processesOnly = false) {
    if (afterPending && refreshRequest) await refreshRequest;
    if (disposed || refreshRequest) return refreshRequest;
    clearTimeout(timer);
    refreshing.value = true;
    refreshRequest = readSites(processesOnly).finally(() => {
      refreshRequest = undefined;
      refreshing.value = false;
      scheduleStatus();
    });
    return refreshRequest;
  }

  async function start(input: StartInput, runtime: { version: string; path: string }, retryId?: string) {
    if (starting.value || disposed) return null;
    starting.value = true;
    startError.value = null;
    try {
      const server = await service.startPhpServer(input);
      if (disposed) return null;
      addActive(server);
      if (retryId) clear(retryId);
      return server.serverId;
    } catch (cause) {
      if (disposed) return null;
      const message = describeError(cause, '本地网站启动失败');
      const { code, serverId } = cause instanceof TauriRuntimeError ? cause : {};
      startError.value = { message, ...(code ? { code } : {}), ...(serverId ? { serverId } : {}) };
      if (serverId && code !== 'PHP_SITE_ALREADY_RUNNING' && code !== 'PHP_SERVER_PORT_IN_USE') {
        seen.add(serverId);
        if (retryId) clear(retryId);
        sites.value = [...sites.value, {
          serverId, runtimeId: input.runtimeId, version: runtime.version, executablePath: runtime.path, docroot: input.docroot,
          name: input.name || phpSiteName(input.docroot), port: input.port, endpoint: `http://127.0.0.1:${input.port}`,
          phase: 'failed', error: message,
        }];
      }
      return null;
    } finally {
      starting.value = false;
      scheduleStatus();
    }
  }

  async function stop(serverId: string) {
    const site = sites.value.find((item) => item.serverId === serverId && item.phase === 'running');
    if (!site || disposed || site.siteId && busySiteIds.value.includes(site.siteId)) return false;
    if (site.siteId) busySiteIds.value = [...busySiteIds.value, site.siteId];
    try {
      return await stopServer(site);
    } finally {
      busySiteIds.value = busySiteIds.value.filter((id) => id !== site.siteId);
    }
  }

  async function stopServer(site: PhpServerState) {
    const serverId = site.serverId;
    const stopping = update(site, { phase: 'stopping', error: '', opening: false });
    try {
      await service.stopPhpServer(serverId);
      if (!disposed) update(stopping, { phase: 'exited', error: '', opening: false });
      return true;
    } catch (cause) {
      if (!disposed) update(stopping, {
        phase: cause instanceof TauriRuntimeError && cause.code === 'PHP_SERVER_NOT_RUNNING' ? 'exited' : 'running',
        error: describeError(cause, '本地网站停止失败'),
      });
      return cause instanceof TauriRuntimeError && cause.code === 'PHP_SERVER_NOT_RUNNING';
    } finally {
      scheduleStatus();
    }
  }

  async function launchSaved(site: PhpSite, expectedServerId?: string | null) {
    const diagnostic = expectedServerId !== undefined;
    startError.value = null;
    try {
      const server = diagnostic ? await service.diagnosePhpSite(site.id, expectedServerId) : await service.startSavedPhpSite(site.id);
      if (disposed) return null;
      if (diagnostic) {
        sites.value = sites.value.map((current) => current.siteId === site.id && current.serverId !== server.serverId
          && (current.serverId === expectedServerId || current.phase === 'running')
          ? { ...current, phase: 'exited', error: '', opening: false }
          : current);
      }
      addActive(server);
      return server.serverId;
    } catch (cause) {
      if (disposed) return null;
      const message = describeError(cause, diagnostic ? '本地网站诊断启动失败' : '本地网站启动失败');
      const { code, serverId } = cause instanceof TauriRuntimeError ? cause : {};
      startError.value = { message, ...(code ? { code } : {}), ...(serverId ? { serverId } : {}) };
      if (diagnostic) {
        await refresh(true);
        if (disposed) return null;
        const running = active.value.find(({ siteId }) => siteId === site.id);
        if (running) {
          update(running, { error: message, opening: false });
          if (!serverId || serverId === running.serverId) return null;
        }
      }
      if (code === 'PHP_SITE_ALREADY_RUNNING') {
        if (!diagnostic) await refresh(true);
      } else {
        const failedId = serverId ?? `failed-${site.id}`;
        sites.value = [...sites.value.filter((item) => item.siteId !== site.id || item.phase !== 'failed'), {
          ...site, siteId: site.id, serverId: failedId, endpoint: `http://127.0.0.1:${site.port}`,
          phase: 'failed', error: message, logsAvailable: Boolean(serverId),
        }];
      }
      return null;
    }
  }

  async function startSaved(site: PhpSite) {
    if (disposed || busySiteIds.value.includes(site.id)) return null;
    const running = active.value.find(({ siteId }) => siteId === site.id);
    if (running) return running.serverId;
    busySiteIds.value = [...busySiteIds.value, site.id];
    try {
      return await launchSaved(site);
    } finally {
      busySiteIds.value = busySiteIds.value.filter((id) => id !== site.id);
      scheduleStatus();
    }
  }

  async function restart(site: PhpSite) {
    if (disposed || busySiteIds.value.includes(site.id)) return;
    busySiteIds.value = [...busySiteIds.value, site.id];
    try {
      const running = active.value.find(({ siteId }) => siteId === site.id);
      if (running && !await stopServer(running)) return;
      return await launchSaved(site);
    } finally {
      busySiteIds.value = busySiteIds.value.filter((id) => id !== site.id);
      scheduleStatus();
    }
  }

  async function diagnose(site: PhpSite, expectedServerId: string | null) {
    if (disposed || busySiteIds.value.includes(site.id)) return null;
    const running = active.value.find(({ siteId }) => siteId === site.id);
    if ((running?.serverId ?? null) !== expectedServerId) return null;
    busySiteIds.value = [...busySiteIds.value, site.id];
    try {
      return await launchSaved(site, expectedServerId);
    } finally {
      busySiteIds.value = busySiteIds.value.filter((id) => id !== site.id);
      scheduleStatus();
    }
  }

  async function open(serverId: string) {
    const site = sites.value.find((item) => item.serverId === serverId && item.phase === 'running' && !item.opening);
    if (!site || disposed) return false;
    const opening = update(site, { opening: true, error: '' });
    try {
      await service.openPhpServer(serverId);
      if (disposed || !sites.value.includes(opening)) return false;
      update(opening, { opening: false, opened: true });
      return true;
    } catch (cause) {
      if (!disposed) update(opening, { opening: false, error: describeError(cause, '无法在浏览器中打开本地网站') });
      return false;
    }
  }

  function clear(serverId: string) {
    sites.value = sites.value.filter((site) => site.serverId !== serverId || site.phase === 'running' || site.phase === 'stopping');
  }

  return { active, sites, websites, starting, busySiteIds, refreshing, startError, statusError, start, startSaved, restart, diagnose, stop, open, refresh, clear };
}
