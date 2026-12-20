<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue';
import { phpSitePathKey } from '../services/phpSiteFields';
import { matchesPhpSiteRuntime, type PhpServerState } from '../services/phpServer';
import { availablePhpInstallations, phpInstallationLabel, usePhpSiteWrite } from '../services/siteManagement';
import { editablePhpProjectIni, phpSiteProjectSettings, type PhpVersionIni } from '../services/siteProject';
import type { PhpIniProject, PhpSite, PhpSiteDraft, RuntimeRecord, RuntimeService } from '../types/runtime';
import PhpServerDialog from './PhpServerDialog.vue';
import PhpSiteConfirmDialog from './PhpSiteConfirmDialog.vue';

const props = defineProps<{
  service: RuntimeService;
  websites: PhpSite[];
  runtimes: RuntimeRecord[];
  defaultId: string | null;
  servers: PhpServerState[];
  initialRuntimeId: string | null;
  loading: boolean;
  error: string;
  preview: boolean;
  configRevision?: number;
  changedIniServerIds?: Set<string>;
  busySiteIds?: string[];
  describeError: (error: unknown, fallback: string) => string;
}>();
const emit = defineEmits<{
  refresh: [];
  changed: [];
  environment: [runtimeId: string | null];
  configure: [runtime: RuntimeRecord, event: MouseEvent];
  configureProject: [runtime: RuntimeRecord, event: MouseEvent, project: PhpIniProject];
  manageExtension: [runtime: RuntimeRecord, event: MouseEvent, project: PhpIniProject | null, name: string];
  download: [];
  import: [];
  logs: [serverId: string, event: MouseEvent];
  open: [serverId: string];
  stop: [serverId: string];
  start: [site: PhpSite];
  restart: [site: PhpSite];
  diagnose: [site: PhpSite, expectedServerId: string | null];
  clearFilter: [];
}>();

const statusFilters = { all: '全部', running: '运行中', stopped: '已停止', error: '异常' } as const;
type Status = Exclude<keyof typeof statusFilters, 'all'>;
const selectedStatus = ref<keyof typeof statusFilters>('all');
const query = ref('');
const runtimeFilter = ref(props.initialRuntimeId ?? '');
const runtimeOptions = computed(() => availablePhpInstallations(props.runtimes));
const newButton = ref<HTMLButtonElement | null>(null);
const siteSearch = ref<HTMLInputElement | null>(null);
const editorDialog = ref<InstanceType<typeof PhpServerDialog> | null>(null);
const writer = usePhpSiteWrite(props.service, props.describeError);
const { pending, busy, planError, applyError } = writer;
const plannedVersionIni = shallowRef<PhpVersionIni | null>(null);
const editor = shallowRef<{ site: PhpSite | null; duplicateOf: PhpSite | undefined } | null>(null);
type LaunchAction = 'start' | 'restart' | 'diagnose';
const launch = shallowRef<{ site: PhpSite; action: LaunchAction; serverId: string | null } | null>(null);
const menuId = ref<string | null>(null);
const detailId = ref<string | null>(null);
const notice = ref('');
const actionError = ref('');
const directoryBusy = ref(false);
let dialogTrigger: HTMLElement | null = null;
let lastActionRow = '';

const isActive = (server: PhpServerState) => server.phase === 'running' || server.phase === 'stopping';
const endpointFor = (port: number) => `http://127.0.0.1:${port}`;

function settingsChanged(saved: PhpSite, other: PhpSite | PhpServerState) {
  const next = phpSiteProjectSettings(saved);
  const current = phpSiteProjectSettings(other);
  return saved.port !== other.port || saved.runtimeId !== other.runtimeId || saved.version !== other.version
    || phpSitePathKey(saved.executablePath) !== phpSitePathKey(other.executablePath)
    || phpSitePathKey(saved.docroot) !== phpSitePathKey(other.docroot)
    || phpSitePathKey(next.projectRoot) !== phpSitePathKey(current.projectRoot)
    || phpSitePathKey(next.runDirectory) !== phpSitePathKey(current.runDirectory)
    || next.serverMode !== current.serverMode || next.laravel !== current.laravel || next.iniMode !== current.iniMode
    || phpSitePathKey(next.iniPath ?? '') !== phpSitePathKey(current.iniPath ?? '');
}

function needsTrust(site: PhpSite) {
  const { laravel, iniMode } = phpSiteProjectSettings(site);
  return laravel || iniMode === 'custom';
}

function runtimeFor(entry: PhpSite | PhpServerState) {
  return runtimeOptions.value.find((runtime) => runtime.version === entry.version && matchesPhpSiteRuntime(entry, runtime));
}

const inspectedSite = computed(() => launch.value?.site ?? props.websites.find((site) => site.id === detailId.value));
const inspectedRuntimeId = computed(() => inspectedSite.value && !inspectedSite.value.bindingRemoved && runtimeFor(inspectedSite.value)?.id);
const inspectedVersionIni = shallowRef<PhpVersionIni | null>(null);
const versionIniStatus = ref('');

watch([inspectedSite, inspectedRuntimeId, () => props.configRevision], async ([site, runtimeId], _previous, onCleanup) => {
  inspectedVersionIni.value = null;
  versionIniStatus.value = '';
  if (!site || !runtimeId || site.project?.iniMode !== 'version') return;
  let current = true;
  onCleanup(() => { current = false; });
  versionIniStatus.value = '正在检查 php.ini…';
  try {
    const { projectRoot, runDirectory, serverMode } = site.project;
    const report = await props.service.inspectPhpSiteProject({
      projectRoot, runDirectory, serverMode, runtimeId, excludeSiteId: site.id, port: null, iniMode: 'version', iniPath: null,
    });
    if (!current) return;
    inspectedVersionIni.value = report;
    versionIniStatus.value = report.versionIniExists ? '' : '未找到可用的 php.ini。';
  } catch (cause) {
    if (current) versionIniStatus.value = props.describeError(cause, '无法检查 php.ini');
  }
});

function rowFor(entry: PhpSite | PhpServerState, linkedServer?: PhpServerState) {
  const site = 'bindingRemoved' in entry ? entry : null;
  const server = 'serverId' in entry ? entry : linkedServer;
  const live = server && isActive(server) ? server : undefined;
  const binding = runtimeFor(entry);
  const problem = site?.problem || (site?.bindingRemoved ? 'PHP 登记已移除，请重新选择 PHP 安装。'
    : site && !binding ? '绑定的 PHP 安装不可用，请重新选择。' : '');
  const status: Status = live ? 'running' : problem || server?.error || server?.phase === 'failed' ? 'error' : 'stopped';
  const restartNeeded = Boolean(site && live && settingsChanged(site, live));
  const id = 'id' in entry ? entry.id : `session:${entry.serverId}`;
  return {
    id, site, server, live, binding, problem, status, restartNeeded,
    iniChanged: Boolean(live && props.changedIniServerIds?.has(live.serverId)),
    projectIni: site ? editablePhpProjectIni(site) : undefined,
    settings: phpSiteProjectSettings(entry, binding, site?.id === inspectedSite.value?.id ? inspectedVersionIni.value : null),
    liveSettings: live ? phpSiteProjectSettings(live, runtimeFor(live)) : undefined,
    name: entry.name, docroot: entry.docroot, executablePath: entry.executablePath, runtimeId: entry.runtimeId,
    version: entry.version, port: entry.port, endpoint: endpointFor(live?.port ?? entry.port),
  };
}

const rows = computed(() => {
  const bySite = new Map<string, PhpServerState>();
  const ids = new Set(props.websites.map(({ id }) => id));
  for (const server of props.servers) {
    if (!server.siteId) continue;
    const current = bySite.get(server.siteId);
    if (!current || isActive(server) || !isActive(current)) bySite.set(server.siteId, server);
  }
  return [
    ...props.websites.map((site) => rowFor(site, bySite.get(site.id))),
    ...props.servers.filter((server) => isActive(server) && (!server.siteId || !ids.has(server.siteId)))
      .map((server) => rowFor(server)),
  ];
});
const runtimeFilters = computed(() => {
  const entries = new Map(runtimeOptions.value.map((runtime) => [
    runtime.id, `${phpInstallationLabel(runtime)} · ${runtime.path}`,
  ]));
  for (const row of rows.value) {
    if (!entries.has(row.runtimeId)) entries.set(row.runtimeId, `PHP ${row.version} · ${row.executablePath}`);
    if (row.live && !entries.has(row.live.runtimeId)) entries.set(row.live.runtimeId, `PHP ${row.live.version} · ${row.live.executablePath}`);
  }
  if (props.initialRuntimeId && !entries.has(props.initialRuntimeId)) entries.set(props.initialRuntimeId, '所选 PHP 安装');
  return entries;
});
const searched = computed(() => {
  const term = query.value.trim().toLowerCase().replaceAll('\\', '/');
  return rows.value.filter((row) => (!runtimeFilter.value || row.runtimeId === runtimeFilter.value || row.live?.runtimeId === runtimeFilter.value)
    && (!term || [row.name, row.settings.projectRoot, row.settings.runDirectory, row.docroot, row.port,
      row.liveSettings?.projectRoot, row.liveSettings?.runDirectory, row.live?.docroot, row.live?.port]
      .some((value) => String(value ?? '').toLowerCase().replaceAll('\\', '/').includes(term))));
});
type SiteRow = (typeof rows.value)[number];

function matchesStatus(row: SiteRow, status: keyof typeof statusFilters) {
  return status === 'all' || row.status === status || (status === 'error' && Boolean(row.problem || row.server?.error));
}

function canLaunch(row: SiteRow, action: LaunchAction) {
  return row.site && row.live?.phase !== 'stopping' && !busy.value && !props.busySiteIds?.includes(row.id)
    && (action === 'diagnose'
      ? row.binding && !row.site.bindingRemoved && row.site.canDiagnose && !row.live?.diagnostic
      : !row.problem);
}

const counts = computed(() => {
  const value = { all: searched.value.length, running: 0, stopped: 0, error: 0 };
  for (const row of searched.value) {
    if (matchesStatus(row, 'error')) value.error++;
    if (row.status !== 'error') value[row.status]++;
  }
  return value;
});
const filtered = computed(() => searched.value.filter((row) => matchesStatus(row, selectedStatus.value)));
const confirmRestartNeeded = computed(() => {
  const plan = pending.value?.plan;
  if (!plan) return false;
  return rowFor(plan.site, props.servers.find((server) => server.siteId === plan.site.id && isActive(server))).restartNeeded;
});
const confirmingServer = computed(() => {
  const id = pending.value?.plan.serverId ?? launch.value?.serverId;
  return props.servers.find((server) => server.serverId === id && isActive(server));
});

watch(() => props.initialRuntimeId, (value) => { runtimeFilter.value = value ?? ''; });
watch([query, runtimeFilter, selectedStatus], () => { menuId.value = null; });
watch(filtered, (current) => {
  if (!lastActionRow || current.some(({ id }) => id === lastActionRow)) return;
  lastActionRow = '';
  if (document.activeElement === document.body) siteSearch.value?.focus();
}, { flush: 'post' });

function resetFilters() {
  query.value = '';
  selectedStatus.value = 'all';
  runtimeFilter.value = '';
  emit('clearFilter');
}

function clearFilters() {
  resetFilters();
  void nextTick(() => siteSearch.value?.focus());
}

function closeOutside(event: PointerEvent) {
  if (!(event.target instanceof Element && event.target.closest('.sites-row-menu'))) menuId.value = null;
}
onMounted(() => document.addEventListener('pointerdown', closeOutside));
onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', closeOutside);
  writer.dispose();
});

function closeMenu(event: Event) {
  if (event.currentTarget instanceof Element) event.currentTarget.closest('details')?.querySelector('summary')?.focus();
  menuId.value = null;
}

function closeWhenFocusLeaves(event: FocusEvent) {
  if (event.currentTarget instanceof Element && event.relatedTarget instanceof Node
    && !event.currentTarget.contains(event.relatedTarget)) menuId.value = null;
}

function keepRowFocus(event: MouseEvent, row: SiteRow) {
  if (event.currentTarget instanceof Element) {
    event.currentTarget.closest('tr')?.querySelector('summary')?.focus();
    lastActionRow = row.id;
  }
}

function rememberTrigger(event: Event) {
  if (!(event.currentTarget instanceof HTMLElement)) return;
  dialogTrigger = event.currentTarget.closest('details')?.querySelector('summary') ?? event.currentTarget;
}

async function restoreFocus() {
  await nextTick();
  const fallback = newButton.value && !newButton.value.disabled ? newButton.value : siteSearch.value;
  (dialogTrigger?.isConnected ? dialogTrigger : fallback)?.focus();
  dialogTrigger = null;
}

function startEditor(event: MouseEvent, site: PhpSite | null, duplicateOf?: PhpSite) {
  if (busy.value) return;
  rememberTrigger(event);
  menuId.value = null;
  planError.value = null;
  editor.value = { site, duplicateOf };
}

function closeEditor() {
  editor.value = null;
  planError.value = null;
  void restoreFocus();
}

async function remove(event: MouseEvent, site: PhpSite) {
  rememberTrigger(event);
  closeMenu(event);
  actionError.value = '';
  notice.value = '';
  await writer.prepare(null, site.id, 'remove');
}

function cancelWrite() {
  writer.cancel();
  if (editor.value) void nextTick(() => editorDialog.value?.focusSave());
  else void restoreFocus();
}

async function confirmWrite() {
  const result = await writer.confirm();
  if (!result) return;
  const { action, plan: { site } } = result;
  if (editor.value && !editor.value.site) resetFilters();
  notice.value = action === 'remove' ? `已移除「${site.name}」的配置。` : `已保存「${site.name}」的配置。`;
  actionError.value = '';
  editor.value = null;
  if (action === 'remove') dialogTrigger = null;
  emit('changed');
  if (action === 'start') emit('start', site);
  if (action === 'restart') emit('restart', site);
  void restoreFocus();
}

function prepareSave(draft: PhpSiteDraft, action: 'save' | 'start' | 'restart', versionIni: PhpVersionIni | null) {
  plannedVersionIni.value = versionIni;
  return writer.prepare(draft, draft.id, action);
}

function requestLaunch(event: MouseEvent, row: SiteRow, action: LaunchAction) {
  if (!row.site || !canLaunch(row, action)) return;
  if (action === 'diagnose' || needsTrust(row.site)) {
    rememberTrigger(event);
    menuId.value = null;
    actionError.value = '';
    launch.value = { site: row.site, action, serverId: row.live?.serverId ?? null };
  } else {
    keepRowFocus(event, row);
    menuId.value = null;
    if (action === 'start') emit('start', row.site);
    else emit('restart', row.site);
  }
}

function cancelLaunch() {
  launch.value = null;
  void restoreFocus();
}

function confirmLaunch() {
  if (!launch.value) return;
  const { site, action, serverId } = launch.value;
  const current = rows.value.find((row) => row.id === site.id);
  if (!current?.site || !canLaunch(current, action) || (current.live?.serverId ?? null) !== serverId
    || current.site.name !== site.name || settingsChanged(current.site, site)) {
    actionError.value = '网站配置或运行状态已变更，请重新确认。';
    cancelLaunch();
    return;
  }
  dialogTrigger = dialogTrigger?.closest('tr')?.querySelector('summary') ?? dialogTrigger;
  lastActionRow = site.id;
  cancelLaunch();
  if (action === 'diagnose') emit('diagnose', site, serverId);
  else if (action === 'start') emit('start', site);
  else emit('restart', site);
}

async function copyAddress(event: MouseEvent, address: string) {
  closeMenu(event);
  actionError.value = '';
  notice.value = '';
  try {
    await navigator.clipboard.writeText(address);
    notice.value = `已复制 ${address}`;
  } catch (cause) {
    actionError.value = props.describeError(cause, '无法复制访问地址');
  }
}

async function openDirectory(event: MouseEvent, site: PhpSite) {
  closeMenu(event);
  directoryBusy.value = true;
  actionError.value = '';
  notice.value = '';
  try {
    await props.service.openPhpSiteDirectory(site.id);
    if (props.preview) notice.value = `已模拟打开「${site.name}」的网站目录。`;
  } catch (cause) {
    actionError.value = props.describeError(cause, '无法打开网站目录');
  } finally {
    directoryBusy.value = false;
  }
}

async function openIniDirectory(runtimeId: string) {
  if (directoryBusy.value) return;
  directoryBusy.value = true;
  actionError.value = '';
  try {
    await props.service.openPhpIniDirectory(runtimeId);
  } catch (cause) {
    actionError.value = props.describeError(cause, '无法打开 php.ini 所在目录');
  } finally {
    directoryBusy.value = false;
  }
}
</script>

<template>
  <section class="site-management" aria-label="本地网站">
    <div class="site-filters" role="group" aria-label="按网站状态筛选">
      <button v-for="(label, status) in statusFilters" :key="status" type="button" :aria-pressed="selectedStatus === status"
        class="site-filter-stat" @click="selectedStatus = status">
        <span>{{ label }}</span><strong>{{ counts[status] }}</strong>
      </button>
    </div>
    <div class="site-toolbar">
      <input ref="siteSearch" v-model="query" type="search" aria-label="搜索网站名称、目录或端口" placeholder="搜索名称、目录或端口" />
      <select v-model="runtimeFilter" aria-label="筛选 PHP 安装" @change="!runtimeFilter && emit('clearFilter')">
        <option value="">全部 PHP 安装</option>
        <option v-for="[id, label] in runtimeFilters" :key="id" :value="id">{{ label }}</option>
      </select>
      <button type="button" ref="newButton" class="button primary" :disabled="(loading && !rows.length) || busy || !runtimeOptions.length"
        @click="startEditor($event, null)">新增网站</button>
    </div>
    <div v-if="error" class="site-feedback">
      <p class="inline-alert" role="alert">{{ error }}</p>
      <button type="button" class="button secondary compact-button" :disabled="loading" @click="emit('refresh')">重试读取</button>
    </div>
    <p v-if="actionError || (!editor && planError)" class="site-feedback inline-alert" role="alert">{{ actionError || planError?.message }}</p>
    <p v-if="notice" class="site-feedback site-notice" role="status">{{ notice }}</p>
    <div v-if="loading && !rows.length" class="site-skeleton panel" role="status" aria-label="正在读取网站配置">
      <span v-for="index in 3" :key="index" aria-hidden="true"></span>
    </div>
    <table v-if="filtered.length" class="sites-table panel" role="table" aria-label="网站列表" :aria-busy="loading">
      <colgroup>
        <col /><col class="sites-col-php" /><col class="sites-col-address" /><col class="sites-col-status" /><col class="sites-col-actions" />
      </colgroup>
      <thead role="rowgroup">
        <tr role="row">
          <th scope="col" role="columnheader">网站与运行目录</th><th scope="col" role="columnheader">PHP 与配置</th>
          <th scope="col" role="columnheader">本机地址</th><th scope="col" role="columnheader">状态</th>
          <th scope="col" role="columnheader">操作</th>
        </tr>
      </thead>
      <tbody role="rowgroup">
        <template v-for="row in filtered" :key="row.id">
          <tr role="row">
            <td role="cell">
              <strong class="sites-cell-title" :title="row.name">{{ row.name }}</strong>
              <span class="sites-cell-detail">{{ row.settings.frameworkLabel }}</span>
              <button type="button" class="sites-path-link" :title="row.docroot"
                :aria-label="`查看项目与运行目录 ${row.name}（${row.settings.runDirectory}，${row.docroot}）`"
                :aria-expanded="detailId === row.id" :aria-controls="detailId === row.id ? `site-paths-${row.id}` : undefined"
                @click="detailId = detailId === row.id ? null : row.id">
                <code class="sites-relative-dir">{{ row.settings.runDirectory }}</code>
                <code class="sites-cell-detail">{{ row.docroot }}</code>
              </button>
            </td>
            <td role="cell">
              <span class="sites-cell-title" :title="row.executablePath">{{ row.binding ? phpInstallationLabel(row.binding) : `PHP ${row.version}` }}</span>
              <span class="sites-cell-detail" :title="row.settings.serverLabel">{{ row.settings.serverLabel }}</span>
              <button v-if="row.settings.iniPath || (row.settings.iniMode === 'version' && row.binding && !row.site?.bindingRemoved)"
                type="button" class="sites-path-link" :title="row.settings.iniPath ?? undefined"
                :aria-label="`查看 ${row.name} 的${row.settings.iniLabel}${row.settings.iniPath ? `（${row.settings.iniPath}）` : ''}`"
                :aria-expanded="detailId === row.id" :aria-controls="detailId === row.id ? `site-paths-${row.id}` : undefined"
                @click="detailId = detailId === row.id ? null : row.id">
                <span class="sites-cell-detail">{{ row.settings.iniLabel }}</span>
              </button>
              <span v-else class="sites-cell-detail" :title="row.settings.iniLabel">{{ row.settings.iniLabel }}</span>
              <span v-if="row.settings.thirdPartyIni" class="sites-cell-detail">第三方安装配置</span>
              <span v-if="row.settings.iniMode === 'custom' && !row.projectIni" class="sites-cell-detail">自选路径 · 只读</span>
              <span v-if="row.live?.diagnostic" class="sites-cell-detail" title="正常重启后按已保存的配置启动">本次未加载 php.ini</span>
            </td>
            <td role="cell">
              <button v-if="row.live" type="button" class="site-address text-button" :title="row.endpoint"
                :disabled="row.live.opening || row.live.phase === 'stopping'" :aria-label="`打开 ${row.name}（${row.endpoint}）`"
                @click="emit('open', row.live.serverId)">{{ row.endpoint }}</button>
              <code v-else class="site-address">{{ row.endpoint }}</code>
            </td>
            <td role="cell">
              <span class="site-state" :class="`site-state-${row.status}`">
                {{ row.live?.phase === 'stopping' ? '停止中' : busySiteIds?.includes(row.id) ? '处理中'
                  : row.server?.phase === 'failed' && !row.live ? '启动失败' : statusFilters[row.status] }}
              </span>
              <span v-if="row.live?.diagnostic" class="site-state site-state-diagnostic">诊断模式</span>
            </td>
            <td role="cell">
              <div class="site-row-actions">
                <button v-if="row.live" type="button" class="button secondary compact-button" :aria-label="`停止 ${row.name}`"
                  :disabled="busy || row.live.phase === 'stopping' || busySiteIds?.includes(row.id)"
                  @click="keepRowFocus($event, row); emit('stop', row.live.serverId)">停止</button>
                <button v-else-if="row.site" type="button" class="button secondary compact-button"
                  :disabled="!canLaunch(row, 'start')" :title="row.problem || undefined"
                  :aria-haspopup="needsTrust(row.site) ? 'dialog' : undefined"
                  @click="requestLaunch($event, row, 'start')">{{ row.server?.phase === 'failed' && !row.problem ? '重试' : '启动' }}</button>
                <button v-if="row.server && row.server.logsAvailable !== false" type="button" class="button ghost compact-button"
                  :aria-label="`查看 ${row.name} 的日志`" aria-haspopup="dialog" @click="emit('logs', row.server.serverId, $event)">日志</button>
                <details class="sites-row-menu runtime-menu" :open="menuId === row.id" @keydown.esc.stop.prevent="closeMenu"
                  @focusout="closeWhenFocusLeaves">
                  <summary class="button ghost compact-button" :aria-label="`${row.name} 的更多操作`"
                    @click.prevent="menuId = menuId === row.id ? null : row.id">更多</summary>
                  <div class="runtime-menu-actions">
                    <button v-if="row.live && row.site" type="button" class="button ghost compact-button"
                      :disabled="!canLaunch(row, 'restart')"
                      :aria-haspopup="needsTrust(row.site) ? 'dialog' : undefined"
                      @click="requestLaunch($event, row, 'restart')">重启</button>
                    <button v-if="row.site" type="button" class="button ghost compact-button" aria-haspopup="dialog"
                      :disabled="!canLaunch(row, 'diagnose')" title="仅本次忽略 php.ini，保留网站配置"
                      @click="requestLaunch($event, row, 'diagnose')">忽略 php.ini 启动</button>
                    <button v-if="row.site && row.binding && !row.site.bindingRemoved" type="button" class="button ghost compact-button"
                      :disabled="busy || busySiteIds?.includes(row.id)" @click="startEditor($event, null, row.site)">另开端口</button>
                    <button v-if="row.site" type="button" class="button ghost compact-button"
                      :disabled="busy || busySiteIds?.includes(row.id)" @click="startEditor($event, row.site)">编辑</button>
                    <button v-if="row.projectIni && row.binding && !row.site?.bindingRemoved" type="button"
                      class="button ghost compact-button" aria-haspopup="dialog" :disabled="busy"
                      @click="closeMenu($event); emit('configureProject', row.binding, $event, row.projectIni)">编辑配置与扩展</button>
                    <button type="button" class="button ghost compact-button" @click="copyAddress($event, row.endpoint)">复制访问地址</button>
                    <button v-if="row.site" type="button" class="button ghost compact-button" :disabled="directoryBusy"
                      @click="openDirectory($event, row.site)">打开网站目录</button>
                    <button v-if="row.binding && !row.site?.bindingRemoved" type="button" class="button ghost compact-button"
                      @click="closeMenu($event); emit('environment', row.binding.id)">查看 PHP 环境</button>
                    <button v-if="row.site" type="button" class="button ghost compact-button site-remove"
                      :disabled="busy || busySiteIds?.includes(row.id)" @click="remove($event, row.site)">移除配置</button>
                  </div>
                </details>
              </div>
            </td>
          </tr>
          <tr v-if="row.problem || row.restartNeeded || row.iniChanged || row.server?.error || (preview && row.live?.opened)"
            class="site-row-feedback" role="row">
            <td role="cell" colspan="5">
              <p v-if="row.problem">
                {{ row.problem }}
                <button v-if="row.site?.problem" type="button" class="text-button" :disabled="loading"
                  @click="emit('refresh')">{{ loading ? '检查中…' : '重新检查' }}</button>
              </p>
              <div v-if="row.restartNeeded && row.live && row.liveSettings" class="site-restart-details">
                <strong>配置待重启</strong>
                <p><b>当前运行</b> · {{ row.liveSettings.projectRoot }}（{{ row.liveSettings.runDirectory }}）
                  · {{ row.live.docroot }} · PHP {{ row.live.version }}（{{ row.live.executablePath }}）
                  · {{ row.liveSettings.serverLabel }} · {{ row.liveSettings.iniLabel }} {{ row.liveSettings.iniPath }}<template v-if="row.live.diagnostic">（本次未加载）</template></p>
                <p><b>待生效</b> · {{ row.settings.projectRoot }}（{{ row.settings.runDirectory }}）
                  · {{ row.docroot }} · PHP {{ row.version }}（{{ row.executablePath }}）
                  · {{ row.settings.serverLabel }} · {{ row.settings.iniLabel }} {{ row.settings.iniPath }}</p>
                <p v-if="row.live.port !== row.port">重启后访问 {{ endpointFor(row.port) }}。</p>
              </div>
              <p v-if="row.iniChanged">
                配置已保存，重启网站后生效。
                <button v-if="canLaunch(row, 'restart')" class="text-button" type="button"
                  :aria-haspopup="row.site && needsTrust(row.site) ? 'dialog' : undefined"
                  @click="requestLaunch($event, row, 'restart')">立即重启</button>
              </p>
              <p v-if="row.server?.error" role="alert">{{ row.server.error }}</p>
              <p v-else-if="preview && row.live?.opened" role="status">已模拟打开地址。</p>
            </td>
          </tr>
          <tr v-if="detailId === row.id" :id="`site-paths-${row.id}`" class="site-row-paths" role="row">
            <td role="cell" colspan="5">
              <dl>
                <dt>项目根目录</dt><dd><code>{{ row.settings.projectRoot }}</code></dd>
                <dt>实际运行目录</dt><dd><code>{{ row.docroot }}</code></dd>
                <dt>PHP 可执行文件</dt><dd><code>{{ row.executablePath }}</code></dd>
                <dt>运行模式</dt><dd>{{ row.settings.serverLabel }}</dd>
                <dt>配置来源</dt>
                <dd>
                  {{ row.settings.iniLabel }} <code v-if="row.settings.iniPath">{{ row.settings.iniPath }}</code>
                  <template v-if="row.settings.iniMode === 'version' && row.binding && !row.site?.bindingRemoved">
                    <span v-if="row.settings.legacyIni" class="site-ini-notice">旧版配置，待迁移</span>
                    <span v-if="row.site?.id === inspectedSite?.id && versionIniStatus" class="sites-cell-detail" role="status">{{ versionIniStatus }}</span>
                    <div class="site-ini-actions">
                      <button class="text-button" type="button" aria-haspopup="dialog" :disabled="busy"
                        @click="emit('configure', row.binding, $event)">编辑配置与扩展</button>
                      <button class="text-button" type="button" :disabled="directoryBusy"
                        @click="openIniDirectory(row.binding.id)">打开目录</button>
                    </div>
                  </template>
                </dd>
              </dl>
            </td>
          </tr>
        </template>
      </tbody>
    </table>
    <div v-else-if="!loading && !error && (query || runtimeFilter || selectedStatus !== 'all' || runtimeOptions.length)" class="site-empty panel">
      <template v-if="query || runtimeFilter || selectedStatus !== 'all'">
        <h2>没有符合筛选条件的网站</h2>
        <button type="button" class="button secondary compact-button" @click="clearFilters">清除筛选</button>
      </template>
      <template v-else-if="runtimeOptions.length">
        <h2>暂时没有本地网站</h2>
        <p>新增时，选择项目目录和对应的 PHP 安装。</p>
      </template>
    </div>
    <div v-if="!loading && !error && !runtimeOptions.length" class="site-empty panel">
      <h2>没有可用的 PHP 安装</h2>
      <p>先下载 PHP 或导入已有安装，即可新建或修复网站。</p>
      <div class="site-empty-actions">
        <button type="button" class="button secondary compact-button" @click="emit('environment', null)">前往环境管理</button>
        <button type="button" class="button ghost compact-button" @click="emit('download')">下载 PHP</button>
        <button type="button" class="button ghost compact-button" @click="emit('import')">手动导入</button>
      </div>
    </div>
    <PhpServerDialog v-if="editor" ref="editorDialog" :runtimes="runtimes" :default-id="defaultId" :sites="websites" :servers="servers"
      :site="editor.site" :duplicate-of="editor.duplicateOf" :choose-docroot="service.choosePhpDocroot"
      :inspect-project="service.inspectPhpSiteProject" :check-extensions="service.checkPhpSiteExtensions" :choose-ini="service.choosePhpSiteIni"
      :open-ini-directory="service.openPhpIniDirectory" :config-revision="configRevision" :changed-ini-server-ids="changedIniServerIds"
      :suggest-port="service.suggestPhpServerPort" :busy="busy" :preview="preview" :error="planError" :describe-error="describeError"
      @close="closeEditor" @change="planError = null" @open="emit('open', $event)" @save="prepareSave"
      @configure="(runtime, event) => emit('configure', runtime, event)"
      @configure-project="(runtime, event, project) => emit('configureProject', runtime, event, project)"
      @manage-extension="(runtime, event, project, name) => emit('manageExtension', runtime, event, project, name)" />
    <PhpSiteConfirmDialog v-if="pending" :site="pending.plan.site" :server-id="pending.plan.serverId" :running="confirmingServer"
      :runtime="runtimeFor(pending.plan.site)" :version-ini="pending.action === 'remove' ? null : plannedVersionIni"
      :action="pending.action" :restart-needed="confirmRestartNeeded" :busy="busy" :error="applyError"
      @cancel="cancelWrite" @confirm="confirmWrite" />
    <PhpSiteConfirmDialog v-else-if="launch" :site="launch.site" :server-id="launch.serverId" :running="confirmingServer"
      :runtime="runtimeFor(launch.site)" :version-ini="inspectedVersionIni"
      :action="launch.action === 'diagnose' ? 'diagnose' : launch.action === 'start' ? 'start-only' : 'restart-only'"
      :restart-needed="false" :busy="false" error=""
      @cancel="cancelLaunch" @confirm="confirmLaunch" />
  </section>
</template>

<style scoped src="./site-management.css"></style>
