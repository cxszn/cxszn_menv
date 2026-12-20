import { computed, reactive } from 'vue';
import type { ClientUpdateDownload, ClientUpdateInfo, ClientUpdateService } from '../services/clientUpdate';

type SiteStatus = 'clear' | 'running' | 'unknown';

export function useClientUpdate(service: ClientUpdateService, readSites: () => Promise<SiteStatus>) {
  const state = reactive({
    visible: false,
    info: null as ClientUpdateInfo | null,
    file: null as ClientUpdateDownload | null,
    previousPath: '',
    task: null as 'check' | 'download' | 'install' | 'folder' | null,
    error: '',
    received: 0,
    attempted: false,
    cancelling: false,
    cancelled: false,
    siteStatus: 'unknown' as SiteStatus | 'checking',
  });
  let cancellation: Promise<boolean> | undefined;

  const planId = computed(() => state.info?.status === 'available' ? state.info.planId : undefined);
  const percent = computed(() => state.info?.sizeBytes
    ? Math.min(100, Math.floor(state.received / state.info.sizeBytes * 100)) : undefined);
  const entryLabel = computed(() => {
    if (state.file) return 'MEnv 更新已下载';
    if (state.task === 'download') return `MEnv 更新下载中${percent.value === undefined ? '' : ` ${percent.value}%`}`;
    return state.task === 'check' ? 'MEnv 更新检查中' : '检查 MEnv 更新';
  });

  async function show() {
    state.visible = true;
    if (!state.task && !state.file && !state.attempted) await check();
    else if (!state.task && state.file) await refreshSiteStatus();
  }

  function hide() {
    state.visible = false;
  }

  async function check() {
    if (state.task || state.siteStatus === 'checking') return;
    state.task = 'check';
    if (state.file) state.previousPath = state.file.path;
    state.file = null;
    state.siteStatus = 'unknown';
    state.info = null;
    state.error = '';
    state.attempted = false;
    state.cancelled = false;
    try {
      state.info = await service.check();
    } catch (error) {
      state.error = (error as Error).message;
    } finally {
      state.task = null;
    }
  }

  async function download() {
    if (state.task || state.file || !planId.value) return;
    state.task = 'download';
    state.attempted = true;
    state.error = '';
    state.received = 0;
    state.cancelled = false;
    try {
      state.file = await service.download(planId.value, (received) => { state.received = received; });
      await refreshSiteStatus();
    } catch (error) {
      state.cancelled = (await cancellation) ?? false;
      if (!state.cancelled) state.error = (error as Error).message;
    } finally {
      await cancellation;
      cancellation = undefined;
      state.cancelling = false;
      state.task = null;
    }
  }

  async function cancel() {
    if (state.task !== 'download' || state.file || state.cancelling || !planId.value) return;
    state.cancelling = true;
    state.error = '';
    cancellation = service.cancel(planId.value).then(() => true, (error: Error) => {
      state.error = error.message;
      state.cancelling = false;
      return false;
    });
    await cancellation;
  }

  async function refreshSiteStatus() {
    if (state.info?.packageKind !== 'installer' || !state.file || state.siteStatus === 'checking') return;
    state.siteStatus = 'checking';
    try {
      state.siteStatus = await readSites();
    } catch {
      state.siteStatus = 'unknown';
    }
  }

  async function openPackage(action: 'install' | 'folder') {
    if (state.task || !state.file || !planId.value) return;
    if (action === 'install' && (state.info?.packageKind !== 'installer' || state.siteStatus !== 'clear')) return;
    const id = planId.value;
    state.task = action;
    state.error = '';
    try {
      if (action === 'install') {
        await refreshSiteStatus();
        if (state.siteStatus !== 'clear') return;
      }
      await service.open(id, action);
    } catch (error) {
      state.error = (error as Error).message;
    } finally {
      state.task = null;
    }
  }

  return { state, planId, percent, entryLabel, show, hide, check, download, cancel, refreshSiteStatus, openPackage };
}
