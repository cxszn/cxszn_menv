<script setup lang="ts">
import { computed, nextTick, onMounted, ref } from 'vue';
import ActivityList from './components/ActivityList.vue';
import AppSidebar from './components/AppSidebar.vue';
import ClientUpdateDialog from './components/ClientUpdateDialog.vue';
import ConfirmDialog from './components/ConfirmDialog.vue';
import PhpCatalogDialog from './components/PhpCatalogDialog.vue';
import PhpFilesConfirmDialog from './components/PhpFilesConfirmDialog.vue';
import PhpImportDialog from './components/PhpImportDialog.vue';
import PhpInstallConfirmDialog from './components/PhpInstallConfirmDialog.vue';
import PhpUpgradeConfirmDialog from './components/PhpUpgradeConfirmDialog.vue';
import PhpConfigDrawer from './components/PhpConfigDrawer.vue';
import PhpServerLogDialog from './components/PhpServerLogDialog.vue';
import OverviewSites from './components/OverviewSites.vue';
import SiteManagement from './components/SiteManagement.vue';
import RuntimeList from './components/RuntimeList.vue';
import StatusPill from './components/StatusPill.vue';
import WebServerDiagnosticsDialog from './components/WebServerDiagnosticsDialog.vue';
import { useClientUpdate } from './components/clientUpdate';
import { createClientUpdateService } from './services/clientUpdate';
import { createMockRuntimeService } from './services/mockRuntimeService';
import { phpSitePathKey } from './services/phpSiteFields';
import { matchesPhpSiteRuntime, phpSitesForProcesses, phpSitesForRuntime, savedPhpSitesForRuntime, usePhpServer, type PhpServerState } from './services/phpServer';
import { createTauriRuntimeService, isTauriRuntime, TauriRuntimeError } from './services/tauriRuntimeService';
import { shouldScanOnStartup } from './services/startupScan';
import { canUpgradeTo, groupPhpRuntimes, matchesPhpArtifact } from './services/phpVersions';
import { environmentCommandBindings, filterEnvironmentRuntimes, formatRecordedTime } from './services/environmentPresentation';
import {
  familyLabels,
  managedPhpPath,
  manualPhpPath,
  type EnvironmentSnapshot,
  type PhpChangeAction,
  type PhpCommandChange,
  type PhpFileAction,
  type PhpFilePlan,
  type PhpIniProject,
  type PhpManualRemoval,
  type PhpUpgradePlan,
  type RuntimeCatalogArtifact,
  type RuntimeInstallPlan,
  type RuntimeRecord,
  type RuntimeFamily,
} from './types/runtime';

const nativeRuntime = isTauriRuntime();
const service = nativeRuntime ? createTauriRuntimeService() : createMockRuntimeService();
const activeView = ref('overview');
const filter = ref<RuntimeFamily | 'all'>('all');
const environmentSearch = ref('');
const snapshot = ref<EnvironmentSnapshot | null>(null);
const selectedRuntimeId = ref<string | null>(null);
const isLoading = ref(true);
const isScanning = ref(false);
const isApplying = ref(false);
const isInstalling = ref(false);
const isCancellingInstall = ref(false);
const installError = ref('');
const errorMessage = ref('');
const pendingRuntimeId = ref<string | null>(null);
const confirmChange = ref<{
  planId: string;
  runtime: RuntimeRecord;
  action: PhpChangeAction;
  commands: PhpCommandChange;
  updating: boolean;
  trigger: HTMLElement | null;
} | null>(null);
const applyError = ref('');
const confirmFiles = ref<{
  action: PhpFileAction;
  plan: PhpFilePlan | null;
  runtime: RuntimeRecord;
  trigger: HTMLElement | null;
  manualRemoval?: PhpManualRemoval;
  loading?: boolean;
  cleanupOperationId?: string | undefined;
} | null>(null);
const phpFilesError = ref('');
const isPhpFilePlanStale = ref(false);
const filesNotice = ref('');
const retryingCleanupId = ref<string | null>(null);
const isCatalogOpen = ref(false);
const isCatalogLoading = ref(false);
const catalogError = ref('');
const catalogRefreshStatus = ref('');
const catalogArtifacts = ref<RuntimeCatalogArtifact[]>([]);
const catalogBusyArtifactId = ref<string | null>(null);
let catalogTrigger: HTMLElement | null = null;
const installPlan = ref<RuntimeInstallPlan | null>(null);
const upgrade = ref<{ plan: PhpUpgradePlan; runtime: RuntimeRecord; trigger: HTMLElement | null; fromCatalog: boolean } | null>(null);
const upgradeError = ref('');
const upgradeNotice = ref<{ message: string; source: RuntimeRecord; cleanupId?: string } | null>(null);
const autoCheckUpdates = ref(true);
const retainedIds = ref(new Set<string>());
const autoCheckKey = 'menv.php.auto-check-updates';
const lastOfficialCheckKey = 'menv.php.last-official-check-at';
const lastOfficialCheckAt = ref<string | null>(null);
const retainedVersionsKey = 'menv.php.retained-runtime-ids';
const installRecoveryChecked = ref(false);
const isPhpImportOpen = ref(false);
const phpImportNotice = ref('');
let phpImportTrigger: HTMLButtonElement | null = null;
const configRuntime = ref<RuntimeRecord | null>(null);
const configProject = ref<PhpIniProject | null>(null);
const configExtension = ref('');
const configTab = ref<'extensions' | 'ini'>('extensions');
const configRevision = ref(0);
const changedIniServerIds = ref(new Set<string>());
let configTrigger: HTMLElement | null = null;
const phpServer = usePhpServer(service, describeError);
const { active: activePhpSites, sites: phpSites, websites, busySiteIds, refreshing: phpSitesRefreshing,
  statusError: phpSitesStatusError } = phpServer;
const clientUpdate = useClientUpdate(createClientUpdateService(), async () => {
  await phpServer.refresh(true);
  if (activePhpSites.value.length) return 'running';
  if (phpSitesStatusError.value || phpSitesRefreshing.value || phpServer.starting.value || busySiteIds.value.length) return 'unknown';
  return 'clear';
});
const { entryLabel: clientUpdateLabel } = clientUpdate;
let clientUpdateTrigger: HTMLElement | null = null;
const phpServerLogId = ref<string | null>(null);
const sitesRuntimeId = ref<string | null>(null);
const runtimeTools = ref<HTMLDetailsElement | null>(null);
const webDiagnosticsOpen = ref(false);
let phpServerLogTrigger: HTMLElement | null = null;

const runtimes = computed(() => snapshot.value?.runtimes ?? []);
const runningPhpSites = computed(() => activePhpSites.value.filter(({ phase }) => phase === 'running'));
const plannedPhpSites = computed(() => {
  const files = confirmFiles.value?.plan?.phpFiles;
  return files?.processes ? phpSitesForProcesses(activePhpSites.value, files.processes, files.installDirectory)
    : new Map<number, PhpServerState>();
});
const upgradePhpSites = computed(() => {
  const source = upgrade.value?.runtime;
  return source ? phpSitesForRuntime(websites.value, activePhpSites.value, source) : [];
});
const filesPhpSites = computed(() => confirmFiles.value
  ? savedPhpSitesForRuntime(websites.value, confirmFiles.value.runtime) : []);
const preservedPhpServers = computed(() => confirmFiles.value?.manualRemoval === 'unregister'
  ? activePhpSites.value.filter((site) => matchesPhpSiteRuntime(site, confirmFiles.value!.runtime)) : []);
const pendingPhpCleanup = computed(() => snapshot.value?.pendingPhpCleanup ?? []);
const changingPhpFiles = computed(() => isApplying.value ? confirmFiles.value : null);
const selectedRuntime = computed(() => runtimes.value.find((runtime) => runtime.id === selectedRuntimeId.value) ?? runtimes.value[0] ?? null);
const activePhp = computed(() => runtimes.value.filter(({ family, activation }) => family === 'php' && activation === 'active'));
const commandBindings = computed(() => environmentCommandBindings(snapshot.value));
const defaultPhp = computed(() => activePhp.value.find(({ id }) => id === commandBindings.value.php));
const phpCommands = computed(() => {
  const versionCommands = Object.entries(commandBindings.value).filter(([command]) => /^php\d\d$/.test(command));
  return Object.fromEntries(versionCommands.map(([command, runtimeId]) => [runtimeId, command]));
});
const composerCommands = computed(() => Object.fromEntries(activePhp.value.map(({ id }) => [
  id, Object.entries(commandBindings.value).filter(([command, runtimeId]) => command.startsWith('composer') && runtimeId === id).map(([command]) => command),
])));
const activeCommandNames = computed(() => Object.keys(commandBindings.value));
const runtimeLabels = computed(() => Object.fromEntries(runtimes.value.map(({ id, family, version, architecture, ts }) => [
  id,
  `${familyLabels[family]} ${version} (${[architecture, ts?.toUpperCase()].filter(Boolean).join(' · ')})`,
])));
const managedCount = computed(() => runtimes.value.filter((runtime) => runtime.availability === 'managed').length);
const runtimeFamilies = computed(() => [...new Set(runtimes.value.map(({ family }) => family))]);
const filteredRuntimes = computed(() => filterEnvironmentRuntimes(runtimes.value, filter.value, environmentSearch.value));
const groups = computed(() => groupPhpRuntimes(runtimes.value, snapshot.value?.phpHistory));
const visibleGroups = computed(() => {
  const filtered = groupPhpRuntimes(filteredRuntimes.value, snapshot.value?.phpHistory);
  return activeView.value === 'overview' ? filtered.slice(0, 4) : filtered;
});
const upgradeBlocked = computed(() => Boolean(pendingRuntimeId.value || confirmChange.value || confirmFiles.value
  || installPlan.value || upgrade.value || isApplying.value || isScanning.value || retryingCleanupId.value));
const upgradeCleanup = computed(() => {
  const id = upgradeNotice.value?.cleanupId;
  const runtime = runtimes.value.find((candidate) => candidate.id === id);
  return runtime && managedPhpPath(runtime) && runtime.activation === 'disabled' && !retainedIds.value.has(runtime.id) ? runtime : null;
});
const upgradeNoticeSiteCount = computed(() => upgradeNotice.value ? phpSiteCount(upgradeNotice.value.source) : 0);

const viewTitle = computed(() => {
  if (activeView.value === 'runtimes') return '环境管理';
  if (activeView.value === 'sites') return '网站管理';
  if (activeView.value === 'activity') return '活动日志';
  return '总览';
});

function describeError(error: unknown, fallback: string): string {
  if (error instanceof TauriRuntimeError) {
    if (error.code === 'PLATFORM_ERROR' && /share a volume|hard link/i.test(error.message)) {
      return `${fallback}：当前 PHP 与 MEnv shim 不在同一磁盘，Windows 硬链接无法创建。请更新到包含跨磁盘 shim 修复的版本后重试（${error.code}）。`;
    }
    const stableMessages: Record<string, string> = {
      DOWNLOAD_FAILED: '下载失败，请检查网络后重试',
      SIZE_MISMATCH: '下载文件大小与签名 catalog 不一致，已拒绝安装',
      HASH_MISMATCH: '下载文件 SHA-256 校验失败，已拒绝安装',
      ARCHIVE_REJECTED: '压缩包路径或内容不安全，已拒绝解压',
      ENTRYPOINT_MISSING: '压缩包中未找到有效的 php.exe',
      VERSION_EXISTS: '目标 PHP 版本已经存在，请刷新环境列表',
      INSTALL_FILESYSTEM_ERROR: '安装目录写入失败，请检查磁盘空间和权限',
      CATALOG_REJECTED: '版本清单校验失败，未执行下载或安装',
      OPERATION_BUSY: '另一个 MEnv 操作正在执行，请稍后重试',
      OPERATION_NOT_CANCELLABLE: '该操作已开始或已结束，当前状态不能取消',
    };
    const message = stableMessages[error.code] ?? error.message;
    const hint = error.nextActions.length > 0 ? ` ${error.nextActions.join(' ')}` : '';
    return `${fallback}：${message}（${error.code}）。${hint}`;
  }
  if (error instanceof Error && error.message) return `${fallback}：${error.message}`;
  return fallback;
}

async function refresh() {
  isLoading.value = true;
  errorMessage.value = '';
  try {
    const loaded = await service.getSnapshot();
    if (shouldScanOnStartup(loaded)) {
      isScanning.value = true;
      snapshot.value = await service.scan();
    } else {
      snapshot.value = loaded;
    }
    selectedRuntimeId.value ??= snapshot.value.runtimes[0]?.id ?? null;
    if (!installRecoveryChecked.value) {
      installRecoveryChecked.value = true;
      try {
        const recovered = await service.listPhpInstallPlans();
        installPlan.value = recovered[0] ?? null;
      } catch (error) {
        // A stale/corrupt recovery file must not hide the current environment
        // snapshot; the native command remains fail-closed and the user can
        // create a fresh plan from the catalog.
        errorMessage.value = describeError(error, '待恢复的 PHP 下载计划读取失败');
      }
    }
  } catch (error) {
    errorMessage.value = describeError(error, '暂时无法读取本地环境状态，请稍后重试');
  } finally {
    isScanning.value = false;
    isLoading.value = false;
  }
}

async function scanEnvironment() {
  isScanning.value = true;
  errorMessage.value = '';
  try {
    snapshot.value = await service.scan();
    await phpServer.refresh(true);
  } catch (error) {
    errorMessage.value = describeError(error, '环境扫描未完成，当前状态保持不变');
  } finally {
    isScanning.value = false;
  }
}

function openPhpConfig(runtime: RuntimeRecord, tab: 'extensions' | 'ini', event: MouseEvent, project: PhpIniProject | null = null, extension = '') {
  if (configRuntime.value) return;
  configTrigger = event.currentTarget as HTMLElement | null;
  configTab.value = tab;
  configProject.value = project;
  configExtension.value = extension === 'zend-opcache' ? 'opcache' : extension;
  configRuntime.value = runtime;
}

async function closePhpConfig() {
  const runtimeId = configRuntime.value?.id;
  configRuntime.value = null;
  configProject.value = null;
  configExtension.value = '';
  configRevision.value++;
  await nextTick();
  if (runtimeId) restoreRuntimeFocus(runtimeId, configTrigger);
  configTrigger = null;
}

function phpConfigSaved() {
  const runtime = configRuntime.value;
  const project = configProject.value;
  if (!runtime) return;
  const projectIni = project ? phpSitePathKey(project.projectRoot) + '\\.cxszn_menv\\php.ini' : null;
  const previous = changedIniServerIds.value;
  changedIniServerIds.value = new Set(activePhpSites.value.filter((server) => {
    if (!server.siteId || server.diagnostic) return false;
    if (previous.has(server.serverId)) return true;
    return projectIni
      ? server.project?.iniMode === 'custom' && phpSitePathKey(server.project.iniPath ?? '') === projectIni
      : server.project?.iniMode === 'version' && matchesPhpSiteRuntime(server, runtime);
  }).map(({ serverId }) => serverId));
  configRevision.value++;
  void refreshEnvironmentAndSites();
}

function viewRuntimeSites(runtime: RuntimeRecord) {
  sitesRuntimeId.value = runtime.id;
  activeView.value = 'sites';
}

async function viewEnvironment(runtimeId: string | null) {
  selectedRuntimeId.value = runtimeId;
  filter.value = 'all';
  environmentSearch.value = '';
  activeView.value = 'runtimes';
  await nextTick();
  if (runtimeId) restoreRuntimeFocus(runtimeId, null);
}

function phpSiteCount(runtime: RuntimeRecord) {
  return phpSitesForRuntime(websites.value, activePhpSites.value, runtime).length;
}

function runningPhpSiteCount(runtime: RuntimeRecord) {
  return runningPhpSites.value.filter((site) => matchesPhpSiteRuntime(site, runtime)).length;
}

async function stopPhpSite(serverId: string, event?: MouseEvent) {
  const trigger = event?.currentTarget as HTMLElement | null;
  await phpServer.stop(serverId);
  await nextTick();
  if (trigger && !trigger.isConnected) document.getElementById('overview-sites')?.focus();
}

function openPhpServerLog(serverId: string, event: MouseEvent) {
  phpServerLogTrigger = event.currentTarget as HTMLElement;
  phpServerLogId.value = serverId;
}

async function closePhpServerLog() {
  phpServerLogId.value = null;
  await nextTick();
  phpServerLogTrigger?.focus();
  phpServerLogTrigger = null;
}

function closeRuntimeTools() {
  if (runtimeTools.value) runtimeTools.value.open = false;
  runtimeTools.value?.querySelector('summary')?.focus();
}

function openWebDiagnostics() {
  closeRuntimeTools();
  webDiagnosticsOpen.value = true;
}

async function closeWebDiagnostics() {
  webDiagnosticsOpen.value = false;
  await nextTick();
  closeRuntimeTools();
}

async function requestPhpChange(runtime: RuntimeRecord, action: PhpChangeAction, event: MouseEvent) {
  if (runtime.family !== 'php' || pendingRuntimeId.value || confirmChange.value || confirmFiles.value || upgrade.value || isApplying.value) return;
  const trigger = event.currentTarget as HTMLElement | null;
  pendingRuntimeId.value = runtime.id;
  errorMessage.value = '';
  applyError.value = '';
  try {
    const { planId, phpCommands: commands } = await service.planPhpChange(action, runtime.id);
    const updating = action === 'enable' && runtime.activation === 'active';
    confirmChange.value = { planId, runtime, action, commands, updating, trigger };
  } catch (error) {
    errorMessage.value = describeError(error, '无法生成变更计划，请刷新后重试');
  } finally {
    pendingRuntimeId.value = null;
    if (!confirmChange.value) {
      await nextTick();
      restoreRuntimeFocus(runtime.id, trigger);
    }
  }
}

async function applyPhpChange() {
  const change = confirmChange.value;
  if (!change || isApplying.value) return;
  isApplying.value = true;
  applyError.value = '';
  try {
    await service.applyPhpChange(change.planId);
    confirmChange.value = null;
    await refresh();
    await nextTick();
    restoreRuntimeFocus(change.runtime.id, change.trigger);
  } catch (error) {
    applyError.value = describeError(error, 'PHP 命令变更未完成');
  } finally {
    isApplying.value = false;
  }
}

async function cancelPhpChange() {
  const change = confirmChange.value;
  if (!change || isApplying.value) return;
  service.cancelPhpChange(change.planId);
  confirmChange.value = null;
  await nextTick();
  restoreRuntimeFocus(change.runtime.id, change.trigger);
}

function restoreRuntimeFocus(runtimeId: string, trigger: HTMLElement | null) {
  const rowButton = document.getElementById(`runtime-row-${runtimeId}`)?.querySelector<HTMLElement>('.runtime-main');
  const listHeading = document.getElementById(activeView.value === 'runtimes' ? 'workspace-title' : 'runtime-panel-title');
  const menuTrigger = trigger?.closest('details:not([open])')?.querySelector('summary');
  const destination = trigger?.isConnected && !trigger.matches(':disabled') && trigger.getClientRects().length
    ? trigger : menuTrigger?.isConnected ? menuTrigger : rowButton ?? listHeading ?? document.getElementById('main-content');
  destination?.focus();
}

function hasPendingPhpCleanup(runtime: RuntimeRecord) {
  const path = (managedPhpPath(runtime) ?? manualPhpPath(runtime))?.toLowerCase();
  if (!path) return false;
  return pendingPhpCleanup.value.some(({ installDirectory, destinationDirectory }) =>
    path === installDirectory.toLowerCase() + '\\php.exe'
    || (destinationDirectory !== null && path === destinationDirectory.toLowerCase() + '\\php.exe'));
}

async function requestPhpFiles(runtime: RuntimeRecord, action: PhpFileAction, event?: MouseEvent) {
  const manual = action === 'uninstall' && manualPhpPath(runtime);
  if (pendingRuntimeId.value || confirmChange.value || confirmFiles.value || upgrade.value || isApplying.value
    || retryingCleanupId.value || isCatalogOpen.value || isScanning.value
    || (!manual && !managedPhpPath(runtime)) || hasPendingPhpCleanup(runtime)
    || (!manual && action === 'uninstall' && retainedIds.value.has(runtime.id))) return;
  const trigger = (event?.currentTarget as HTMLElement | null | undefined) ?? null;
  errorMessage.value = '';
  phpFilesError.value = '';
  isPhpFilePlanStale.value = false;
  if (manual) {
    confirmFiles.value = { action, plan: null, runtime, trigger };
    await loadManualPhpFiles('unregister');
    return;
  }
  pendingRuntimeId.value = runtime.id;
  try {
    const plan = await service.planPhpFiles(action, runtime.id);
    confirmFiles.value = { action, plan, runtime, trigger };
  } catch (error) {
    errorMessage.value = describeError(error, '无法读取本次操作的文件范围');
  } finally {
    pendingRuntimeId.value = null;
    if (!confirmFiles.value) {
      await nextTick();
      restoreRuntimeFocus(runtime.id, trigger);
    }
  }
}

async function loadManualPhpFiles(mode = confirmFiles.value?.manualRemoval) {
  const change = confirmFiles.value;
  if (!change || !mode || !manualPhpPath(change.runtime) || change.loading || change.cleanupOperationId || isApplying.value) return;
  if (change.plan) service.cancelPhpFiles(change.plan.planId);
  change.plan = null;
  change.manualRemoval = mode;
  change.loading = true;
  phpFilesError.value = '';
  isPhpFilePlanStale.value = false;
  try {
    const plan = await service.planPhpFiles('uninstall', change.runtime.id, mode);
    if (confirmFiles.value === change) change.plan = plan;
    else service.cancelPhpFiles(plan.planId);
  } catch (error) {
    if (confirmFiles.value === change) phpFilesError.value = describeError(error, '无法生成本次卸载计划');
  } finally {
    change.loading = false;
  }
}

async function refreshEnvironmentAndSites() {
  const sites = phpServer.refresh(true);
  try {
    snapshot.value = await service.getSnapshot();
  } catch (error) {
    errorMessage.value = describeError(error, '环境列表读取失败，请重新扫描');
  }
  await sites;
}

async function applyPhpFiles(planId: string, approvedPermanentDeletion: boolean) {
  const change = confirmFiles.value;
  if (!change || change.loading || isApplying.value || retryingCleanupId.value || isPhpFilePlanStale.value) return;
  const { action, plan, runtime, trigger, cleanupOperationId, manualRemoval } = change;
  if (!plan || plan.planId !== planId || plan.phpFiles.manualRemoval !== manualRemoval) return;
  const uninstalling = action === 'uninstall' && !cleanupOperationId;
  if (uninstalling && (!plan.phpFiles.processes || (manualRemoval === 'delete-directory' && !approvedPermanentDeletion)
    || (manualRemoval === 'unregister' && plan.phpFiles.processes.length !== 0))) return;
  const stopsProcesses = uninstalling && manualRemoval !== 'unregister';
  isApplying.value = true;
  phpFilesError.value = '';
  errorMessage.value = '';
  phpImportNotice.value = '';
  filesNotice.value = '';
  try {
    if (cleanupOperationId) await service.retryPhpCleanup(cleanupOperationId);
    else await service.applyPhpFiles(plan.planId);
  } catch (error) {
    if (error instanceof TauriRuntimeError && error.code === 'PHP_CLEANUP_REQUIRED' && (cleanupOperationId || error.nextActions[0])) {
      change.cleanupOperationId = cleanupOperationId ?? error.nextActions[0];
      phpFilesError.value = error.message;
      await refreshEnvironmentAndSites();
    } else {
      phpFilesError.value = describeError(error, cleanupOperationId ? '清理未完成' : 'PHP 文件操作未完成');
      const stale = error instanceof TauriRuntimeError && (error.code === 'PLAN_STALE' || error.code === 'PLAN_EXPIRED');
      if (!cleanupOperationId && manualRemoval) {
        service.cancelPhpFiles(plan.planId);
        isPhpFilePlanStale.value = true;
        if (stale) phpFilesError.value += ' 请刷新计划并重新核对。';
      } else if (stale && !cleanupOperationId) {
        isPhpFilePlanStale.value = true;
        phpFilesError.value += ' 请关闭弹窗并重新生成计划。';
      }
    }
    if (stopsProcesses) await phpServer.refresh(true);
    isApplying.value = false;
    return;
  }

  const verb = action === 'migrate' ? '迁移' : '卸载';
  filesNotice.value = manualRemoval === 'unregister' ? `已移除 PHP ${runtime.version} 的登记`
    : manualRemoval === 'delete-directory' ? `已永久删除外部 PHP ${runtime.version} 目录并移除登记`
    : `已${verb} PHP ${runtime.version}`;
  if (action === 'uninstall' && plan.phpCommands?.previousDefaultId === runtime.id) filesNotice.value += '，已取消默认 php';
  if (stopsProcesses) {
    await phpServer.refresh(true);
  }
  if (action === 'uninstall' && upgradeNotice.value?.cleanupId === runtime.id) delete upgradeNotice.value.cleanupId;
  await refreshEnvironmentAndSites();
  const destination = plan.phpFiles.destinationDirectory;
  const migrated = destination && runtimes.value.find(({ path }) => path?.toLowerCase() === destination.toLowerCase() + '\\php.exe');
  if (migrated && retainedIds.value.delete(runtime.id)) {
    retainedIds.value.add(migrated.id);
    saveRetainedVersions();
  }
  if (selectedRuntimeId.value === runtime.id) selectedRuntimeId.value = migrated ? migrated.id : null;
  confirmFiles.value = null;
  isApplying.value = false;
  await nextTick();
  restoreRuntimeFocus(migrated ? migrated.id : runtime.id, trigger);
}

async function cancelPhpFiles() {
  const change = confirmFiles.value;
  if (!change || isApplying.value) return;
  if (change.plan) service.cancelPhpFiles(change.plan.planId);
  confirmFiles.value = null;
  await nextTick();
  restoreRuntimeFocus(change.runtime.id, change.trigger);
}

async function retryPhpCleanup(operationId: string) {
  if (retryingCleanupId.value || isApplying.value) return;
  retryingCleanupId.value = operationId;
  errorMessage.value = '';
  filesNotice.value = '';
  try {
    await service.retryPhpCleanup(operationId);
    filesNotice.value = 'PHP 文件清理已完成';
  } catch (error) {
    errorMessage.value = error instanceof TauriRuntimeError && error.code === 'PHP_CLEANUP_REQUIRED'
      ? error.message : describeError(error, 'PHP 文件清理未完成');
  } finally {
    await refreshEnvironmentAndSites();
    retryingCleanupId.value = null;
  }
}

async function openPhpCatalog(event?: MouseEvent) {
  if (pendingRuntimeId.value || confirmChange.value || confirmFiles.value || installPlan.value || upgrade.value) return;
  catalogTrigger = (event?.currentTarget as HTMLElement | null) ?? (document.activeElement as HTMLElement | null);
  isCatalogOpen.value = true;
  if (!catalogArtifacts.value.length) await loadPhpCatalog();
}

async function loadPhpCatalog(refreshFromWeb = false, silent = false) {
  if (isCatalogLoading.value) return;
  isCatalogLoading.value = true;
  catalogError.value = '';
  catalogRefreshStatus.value = '';
  try {
    if (!catalogArtifacts.value.length || !refreshFromWeb) catalogArtifacts.value = await service.listPhpCatalog();
    if (refreshFromWeb && nativeRuntime) {
      catalogArtifacts.value = await service.listPhpCatalog(true);
      lastOfficialCheckAt.value = new Date().toISOString();
      localStorage.setItem(lastOfficialCheckKey, lastOfficialCheckAt.value);
      if (!silent) catalogRefreshStatus.value = '已检查 PHP 官网版本。';
    } else if (refreshFromWeb) {
      catalogRefreshStatus.value = '浏览器预览使用示例清单。';
    }
  } catch (error) {
    if (!silent || isCatalogOpen.value) {
      catalogError.value = describeError(error, refreshFromWeb ? '检查 PHP 更新失败，可继续使用现有版本' : '暂时无法读取 PHP 版本清单');
    }
  } finally {
    isCatalogLoading.value = false;
  }
}

async function focusAfterPhpCatalog() {
  await nextTick();
  (catalogTrigger?.isConnected ? catalogTrigger : document.getElementById('main-content'))?.focus();
  catalogTrigger = null;
}

function closePhpCatalog() {
  if (catalogBusyArtifactId.value) return;
  isCatalogOpen.value = false;
  catalogError.value = '';
  void focusAfterPhpCatalog();
}

async function requestPhpInstall(artifact: RuntimeCatalogArtifact) {
  if (catalogBusyArtifactId.value || installPlan.value || upgrade.value) return;
  catalogBusyArtifactId.value = artifact.artifactId;
  catalogError.value = '';
  installError.value = '';
  try {
    installPlan.value = await service.planPhpInstall(artifact.artifactId);
    isCatalogOpen.value = false;
  } catch (error) {
    catalogError.value = describeError(error, '无法生成下载计划');
  } finally {
    catalogBusyArtifactId.value = null;
  }
}

async function cancelPhpInstall() {
  if (!installPlan.value || isInstalling.value || isCancellingInstall.value) return;
  isCancellingInstall.value = true;
  installError.value = '';
  try {
    await service.cancelPhpInstall(installPlan.value.planId);
    installPlan.value = null;
    await focusAfterPhpCatalog();
  } catch (error) {
    installError.value = describeError(error, 'PHP 安装计划取消失败，请重试');
  } finally {
    isCancellingInstall.value = false;
  }
}

async function applyPhpInstall() {
  if (!installPlan.value || isInstalling.value || isCancellingInstall.value) return;
  isInstalling.value = true;
  installError.value = '';
  errorMessage.value = '';
  try {
    snapshot.value = await service.applyPhpInstall(installPlan.value.planId);
    installPlan.value = null;
    await focusAfterPhpCatalog();
  } catch (error) {
    installError.value = describeError(error, 'PHP 下载或安装未完成，未发布半成品目录');
  } finally {
    isInstalling.value = false;
  }
}

function dismissPhpInstall() {
  if (isInstalling.value || isCancellingInstall.value) return;
  installPlan.value = null;
  installError.value = '';
  void focusAfterPhpCatalog();
}

async function requestPhpUpgrade(runtime: RuntimeRecord, artifact: RuntimeCatalogArtifact | null, rollback: RuntimeRecord | null, event?: MouseEvent) {
  if (upgradeBlocked.value || catalogBusyArtifactId.value || hasPendingPhpCleanup(runtime)) return;
  const currentGroup = groups.value.find(({ current }) => current.id === runtime.id);
  const current = currentGroup?.current;
  if (!current || (artifact ? !canUpgradeTo(current, artifact)
    : !rollback || currentGroup.rollback?.id !== rollback.id || hasPendingPhpCleanup(rollback))) return;
  if (artifact && runtimes.value.some((candidate) => matchesPhpArtifact(candidate, artifact) && hasPendingPhpCleanup(candidate))) return;
  const fromCatalog = isCatalogOpen.value;
  const trigger = (event?.currentTarget as HTMLElement | null | undefined) ?? catalogTrigger;
  pendingRuntimeId.value = runtime.id;
  catalogBusyArtifactId.value = fromCatalog ? artifact?.artifactId ?? null : null;
  errorMessage.value = '';
  catalogError.value = '';
  upgradeError.value = '';
  try {
    const plan = await service.planPhpUpgrade(runtime.id, artifact?.artifactId ?? null, rollback?.id ?? null);
    upgrade.value = { plan, runtime: current, trigger, fromCatalog };
    isCatalogOpen.value = false;
  } catch (error) {
    const message = describeError(error, artifact ? '无法生成 PHP 升级计划' : '无法生成 PHP 回退计划');
    if (fromCatalog) catalogError.value = message;
    else errorMessage.value = message;
  } finally {
    pendingRuntimeId.value = null;
    catalogBusyArtifactId.value = null;
    if (!upgrade.value && !fromCatalog) {
      await nextTick();
      restoreRuntimeFocus(runtime.id, trigger);
    }
  }
}

async function applyPhpUpgrade(keepSource: boolean) {
  const change = upgrade.value;
  if (!change || isApplying.value || upgradeError.value) return;
  const { plan, runtime, trigger, fromCatalog } = change;
  const { artifactId, targetVersion, targetExecutable, targetExists } = plan.phpUpgrade;
  isApplying.value = true;
  try {
    await service.applyPhpUpgrade(plan.planId);
  } catch (error) {
    upgradeError.value = describeError(error, artifactId ? 'PHP 升级未完成' : 'PHP 回退未完成');
    isApplying.value = false;
    return;
  }
  await refreshEnvironmentAndSites();
  const newRuntime = runtimes.value.find((candidate) => candidate.path?.toLowerCase() === targetExecutable.toLowerCase());
  if (newRuntime && selectedRuntimeId.value === runtime.id) selectedRuntimeId.value = newRuntime.id;
  const verb = !artifactId ? '回退到' : targetExists ? '切换到' : '升级到';
  upgradeNotice.value = {
    message: `已${verb} PHP ${targetVersion}。`,
    source: runtime,
    ...(artifactId && newRuntime ? { cleanupId: runtime.id } : {}),
  };
  upgrade.value = null;
  isApplying.value = false;
  if (fromCatalog) await focusAfterPhpCatalog();
  else {
    await nextTick();
    restoreRuntimeFocus(newRuntime?.id ?? runtime.id, trigger);
  }
  if (!keepSource && upgradeCleanup.value) await requestPhpFiles(upgradeCleanup.value, 'uninstall');
}

async function cancelPhpUpgrade() {
  const change = upgrade.value;
  if (!change || isApplying.value) return;
  service.cancelPhpUpgrade(change.plan.planId);
  upgrade.value = null;
  if (change.fromCatalog) await focusAfterPhpCatalog();
  else {
    await nextTick();
    restoreRuntimeFocus(change.runtime.id, change.trigger);
  }
}

function saveRetainedVersions() {
  localStorage.setItem(retainedVersionsKey, [...retainedIds.value].join('\n'));
}

function toggleVersionRetention(runtime: RuntimeRecord) {
  if (!retainedIds.value.delete(runtime.id)) retainedIds.value.add(runtime.id);
  saveRetainedVersions();
}

function saveAutoCheckPreference() {
  localStorage.setItem(autoCheckKey, String(autoCheckUpdates.value));
}

function openPhpImport(event?: MouseEvent) {
  if (upgradeBlocked.value) return;
  phpImportNotice.value = '';
  phpImportTrigger = (event?.currentTarget as HTMLButtonElement | null) ?? (document.activeElement as HTMLButtonElement | null);
  isPhpImportOpen.value = true;
}

async function closePhpImport() {
  isPhpImportOpen.value = false;
  await nextTick();
  phpImportTrigger?.focus();
  phpImportTrigger = null;
}

async function phpImported(updated: EnvironmentSnapshot, runtime: RuntimeRecord) {
  snapshot.value = updated;
  selectedRuntimeId.value = runtime.id;
  if (filter.value !== 'all' && filter.value !== 'php') filter.value = 'all';
  filesNotice.value = '';
  phpImportNotice.value = `已导入 PHP ${runtime.version}`;
  await closePhpImport();
}

function selectRuntime(runtime: RuntimeRecord) {
  selectedRuntimeId.value = runtime.id;
  if (activeView.value === 'overview') activeView.value = 'runtimes';
}

function formatPlatform() {
  return snapshot.value?.platformLabel ?? 'Windows 11 · 当前用户';
}

function openClientUpdate(event: MouseEvent) {
  clientUpdateTrigger = event.currentTarget as HTMLElement;
  void clientUpdate.show();
}

async function closeClientUpdate() {
  clientUpdate.hide();
  await nextTick();
  clientUpdateTrigger?.focus();
  clientUpdateTrigger = null;
}

onMounted(async () => {
  autoCheckUpdates.value = localStorage.getItem(autoCheckKey) !== 'false';
  retainedIds.value = new Set(localStorage.getItem(retainedVersionsKey)?.split('\n').filter(Boolean));
  lastOfficialCheckAt.value = localStorage.getItem(lastOfficialCheckKey);
  await Promise.all([refresh(), phpServer.refresh()]);
  await loadPhpCatalog(nativeRuntime && autoCheckUpdates.value, true);
});
</script>

<template>
  <a class="skip-link" href="#main-content">跳转到主要内容</a>
  <div class="app-shell">
    <AppSidebar :active-view="activeView" :running-site-count="runningPhpSites.length" :status-unknown="Boolean(phpSitesStatusError)"
      :update-label="clientUpdateLabel" @update="openClientUpdate" @select="sitesRuntimeId = null; activeView = $event" />

    <main id="main-content" class="main-content" tabindex="-1">
      <header class="topbar">
        <div>
          <p class="breadcrumb"><span>MEnv</span><span aria-hidden="true">/</span>{{ viewTitle }}</p>
          <h1 id="workspace-title">{{ viewTitle }}</h1>
        </div>
        <div class="topbar-actions">
          <span class="platform-label"><span class="platform-dot" aria-hidden="true" />{{ formatPlatform() }}</span>
          <button type="button" class="avatar-button" aria-label="当前用户 Developer">D</button>
        </div>
      </header>


      <div v-if="errorMessage" class="inline-alert" role="alert">
        <span aria-hidden="true">!</span>{{ errorMessage }}
        <button type="button" class="alert-close" aria-label="关闭提示" @click="errorMessage = ''">×</button>
      </div>

      <div v-if="filesNotice" class="php-files-notice">
        <span role="status">{{ filesNotice }}</span>
        <button type="button" class="alert-close" aria-label="关闭提示" @click="filesNotice = ''">×</button>
      </div>
      <div v-if="upgradeNotice" class="php-files-notice">
        <span role="status">{{ upgradeNotice.message }}<template v-if="upgradeNoticeSiteCount">
          {{ upgradeNoticeSiteCount }} 个网站继续使用 PHP {{ upgradeNotice.source.version }}。
        </template></span>
        <button v-if="upgradeNoticeSiteCount" type="button" class="text-button"
          @click="viewRuntimeSites(upgradeNotice.source)">查看网站</button>
        <button v-if="upgradeCleanup" type="button" class="text-button" :disabled="upgradeBlocked || hasPendingPhpCleanup(upgradeCleanup)"
          @click="requestPhpFiles(upgradeCleanup, 'uninstall', $event)">清理旧版 {{ upgradeCleanup.version }}</button>
        <button type="button" class="alert-close" aria-label="关闭升级结果" @click="upgradeNotice = null">×</button>
      </div>
      <section v-if="pendingPhpCleanup.length && (activeView === 'overview' || activeView === 'runtimes')" class="php-files-recovery" aria-label="待清理的 PHP 文件">
        <div v-for="cleanup in pendingPhpCleanup" :key="cleanup.operationId" class="php-files-recovery-row">
          <div>
            <strong>{{ cleanup.manualRemoval === 'unregister' ? 'PHP 已移除登记，MEnv 文件待清理'
              : cleanup.destinationDirectory ? '迁移已生效，旧文件待清理' : 'PHP 已从列表移除，文件待清理' }}</strong>
            <code class="confirm-path">{{ cleanup.installDirectory }}{{ cleanup.manualRemoval === 'unregister' ? '（外部目录保留）' : '' }}</code>
          </div>
          <button type="button" class="button secondary" :disabled="Boolean(retryingCleanupId) || isApplying" @click="retryPhpCleanup(cleanup.operationId)">
            {{ retryingCleanupId === cleanup.operationId ? '正在清理…' : '重试清理' }}
          </button>
        </div>
      </section>

      <div v-if="isLoading && !snapshot" class="loading-state" role="status" aria-live="polite">
        <div class="loading-bar" />
        <p>正在读取本地环境状态…</p>
      </div>

      <template v-else-if="activeView === 'overview'">
        <section class="hero-grid" aria-labelledby="hero-title">
          <div class="hero-card">
            <div class="hero-copy">
              <p class="eyebrow">ENVIRONMENT CONTROL CENTER</p>
              <h2 id="hero-title">把开发环境，<em>交给你</em>。</h2>
              <p class="hero-description">统一发现、切换和诊断本机环境。每次变更都有明确范围，外部安装保持原样。</p>
              <div class="hero-actions">
                <button type="button" class="button primary" :disabled="isScanning" @click="scanEnvironment">
                  <span v-if="isScanning" class="button-spinner" aria-hidden="true" />
                  {{ isScanning ? '扫描中…' : '扫描环境' }}
                </button>
                <button type="button" class="button ghost" @click="activeView = 'runtimes'">查看环境 <span aria-hidden="true">→</span></button>
              </div>
            </div>
            <div class="hero-orbit" aria-hidden="true">
              <span class="orbit-ring ring-one" />
              <span class="orbit-ring ring-two" />
              <span class="orbit-core">M</span>
              <span class="orbit-tag tag-php">php</span>
              <span class="orbit-tag tag-python">python</span>
              <span class="orbit-tag tag-node">node</span>
            </div>
          </div>

          <div class="active-card">
            <div class="card-heading">
              <div>
                <h2>{{ defaultPhp ? `默认 PHP ${defaultPhp.version}` : 'MEnv 默认 php 未设置' }}</h2>
              </div>
            </div>
            <div v-if="defaultPhp" class="active-details">
              <div class="active-icon family-php" aria-hidden="true">php</div>
              <div>
                <p>{{ [defaultPhp.architecture, defaultPhp.ts?.toUpperCase()].filter(Boolean).join(' · ') }}</p>
                <code>{{ defaultPhp.path }}</code>
              </div>
            </div>
            <p v-if="activePhp.length" class="active-command-summary">
              已启用 {{ activePhp.length }} 个 PHP 版本
              <template v-if="activeCommandNames.length"> · <code>{{ activeCommandNames.join('、') }}</code></template>
            </p>
            <div class="lease-row">
              <span class="lease-dot" aria-hidden="true" />
              <span>MEnv 的用户级 PATH</span>
              <strong>{{ snapshot?.pathLease.enabled ? '已启用' : '未启用' }}</strong>
            </div>
          </div>
        </section>

        <section class="metric-grid" aria-label="环境概览">
          <div class="metric-card"><span class="metric-label">已托管环境</span><strong>{{ managedCount }}</strong><span class="metric-note">可由 MEnv 管理</span></div>
          <div class="metric-card"><span class="metric-label">已启用 PHP</span><strong>{{ activePhp.length }}</strong><span class="metric-note">已启用的具体安装</span></div>
          <div class="metric-card"><span class="metric-label">已保存网站</span><strong>{{ phpSitesStatusError ? '—' : websites.length }}</strong><span class="metric-note">本机保存的配置</span></div>
          <div class="metric-card"><span class="metric-label">运行中网站</span><strong>{{ phpSitesStatusError ? '—' : runningPhpSites.length }}</strong><span class="metric-note">当前活跃进程</span></div>
        </section>

        <OverviewSites :sites="activePhpSites" :error="phpSitesStatusError" :loading="phpSitesRefreshing"
          @all="sitesRuntimeId = null; activeView = 'sites'" @refresh="phpServer.refresh(true)"
          @open="phpServer.open" @logs="openPhpServerLog" @stop="stopPhpSite" />

        <section class="content-grid">
          <div class="panel runtime-panel" aria-labelledby="runtime-panel-title">
            <div class="panel-heading runtime-toolbar">
              <div><p class="eyebrow">RUNTIMES</p><h2 id="runtime-panel-title" tabindex="-1">环境状态</h2></div>
              <div class="panel-heading-actions">
                <button type="button" class="text-button" :disabled="isCatalogLoading" @click="loadPhpCatalog(true)">{{ isCatalogLoading ? '检查中…' : '检查 PHP 更新' }}</button>
                <button type="button" class="button ghost compact-button" @click="openPhpCatalog">下载 PHP</button>
                <button type="button" class="button secondary compact-button" aria-haspopup="dialog" :disabled="upgradeBlocked" @click="openPhpImport">手动导入</button>
                <button type="button" class="text-button" @click="activeView = 'runtimes'">全部查看 <span aria-hidden="true">→</span></button>
              </div>
            </div>
            <p v-if="phpImportNotice" class="php-update-status" role="status">{{ phpImportNotice }}</p>
            <div class="filter-bar" role="group" aria-label="环境筛选">
              <button type="button" class="filter-button" :class="{ selected: filter === 'all' }" :aria-pressed="filter === 'all'" @click="filter = 'all'">全部 <span>{{ runtimes.length }}</span></button>
              <button v-for="family in runtimeFamilies" :key="family" type="button" class="filter-button"
              :class="{ selected: filter === family }" :aria-pressed="filter === family" @click="filter = family">{{ familyLabels[family] }} <span>{{ runtimes.filter((runtime) => runtime.family === family).length }}</span></button>
            </div>
            <label class="environment-search">搜索环境<input v-model="environmentSearch" type="search" placeholder="名称、版本或路径" /></label>
            <p v-if="catalogError || catalogRefreshStatus" class="php-update-status" :role="catalogError ? 'alert' : 'status'">{{ catalogError || catalogRefreshStatus }}</p>
            <RuntimeList v-if="visibleGroups.length" class="runtime-list" role="list" aria-label="环境列表" :aria-busy="isScanning"
              :groups="visibleGroups" :artifacts="catalogArtifacts" :commands="phpCommands" :composer-commands="composerCommands" :default-id="defaultPhp?.id ?? null"
              :selected-id="selectedRuntime?.id ?? null" :pending-id="pendingRuntimeId" :changing-files="changingPhpFiles"
              :files-blocked="hasPendingPhpCleanup" :retained-ids="retainedIds" :upgrade-blocked="upgradeBlocked" :site-count="phpSiteCount" :running-site-count="runningPhpSiteCount"
              @select="selectRuntime" @change="requestPhpChange" @configure="openPhpConfig" @files="requestPhpFiles"
              @view-sites="viewRuntimeSites"
              @upgrade="(runtime, artifact, event) => requestPhpUpgrade(runtime, artifact, null, event)"
              @rollback="(runtime, target, event) => requestPhpUpgrade(runtime, null, target, event)" @retain="toggleVersionRetention" />
            <div v-else class="runtime-empty" role="status">
              <span>{{ isScanning ? '正在扫描环境…' : filter === 'php' && !environmentSearch ? '未发现 PHP。可下载或重新扫描。' : '当前筛选下没有环境。' }}</span>
              <button v-if="!isScanning && filter !== 'all' && runtimes.length" type="button" class="text-button" @click="filter = 'all'">查看全部</button>
            </div>
          </div>

          <aside class="panel activity-panel" aria-labelledby="activity-panel-title">
            <div class="panel-heading"><div><p class="eyebrow">AUDIT TRAIL</p><h2 id="activity-panel-title">最近活动</h2></div><button type="button" class="icon-button subtle" aria-label="刷新活动" title="刷新" @click="refresh">↻</button></div>
            <ActivityList :activities="snapshot?.activities ?? []" />
            <button type="button" class="card-link activity-link" @click="activeView = 'activity'">查看完整日志 <span aria-hidden="true">→</span></button>
          </aside>
        </section>
      </template>

      <template v-else-if="activeView === 'runtimes'">
        <section class="panel full-runtime-panel" aria-labelledby="workspace-title">
          <div class="panel-heading runtime-toolbar">
            <div class="environment-checks"><span class="panel-subtitle">{{ runtimes.length }} 个环境</span>
              <span class="panel-subtitle">最近扫描：{{ formatRecordedTime(snapshot?.lastScanAt, '暂无记录') }}</span>
              <span class="panel-subtitle">上次官网更新检查：{{ formatRecordedTime(lastOfficialCheckAt) }}</span>
            </div>
            <div class="panel-heading-actions">
              <button type="button" class="button ghost" :disabled="isCatalogLoading" @click="loadPhpCatalog(true)">{{ isCatalogLoading ? '检查中…' : '检查 PHP 更新' }}</button>
              <button type="button" class="button primary" @click="openPhpCatalog">下载 PHP</button>
              <button type="button" class="button secondary" aria-haspopup="dialog" :disabled="upgradeBlocked" @click="openPhpImport">手动导入</button>
              <button type="button" class="button secondary" :disabled="isScanning" @click="scanEnvironment">{{ isScanning ? '扫描中…' : '重新扫描' }}</button>
              <details ref="runtimeTools" class="runtime-menu runtime-tools" name="php-runtime-actions" @keydown.esc.stop.prevent="closeRuntimeTools">
                <summary class="button secondary">工具 <span aria-hidden="true">▾</span></summary>
                <div class="runtime-menu-actions">
                  <button type="button" class="text-button" aria-haspopup="dialog" @click="openWebDiagnostics">Web 服务诊断</button>
                </div>
              </details>
            </div>
          </div>
          <p v-if="phpImportNotice" class="php-update-status" role="status">{{ phpImportNotice }}</p>
          <div class="filter-bar large" role="group" aria-label="环境筛选">
            <button type="button" class="filter-button" :class="{ selected: filter === 'all' }" :aria-pressed="filter === 'all'" @click="filter = 'all'">全部 <span>{{ runtimes.length }}</span></button>
            <button v-for="family in runtimeFamilies" :key="family" type="button" class="filter-button"
              :class="{ selected: filter === family }" :aria-pressed="filter === family" @click="filter = family">{{ familyLabels[family] }} <span>{{ runtimes.filter((runtime) => runtime.family === family).length }}</span></button>
            <label v-if="nativeRuntime" class="auto-update-toggle"><input v-model="autoCheckUpdates" type="checkbox" @change="saveAutoCheckPreference" /> 启动时检查 PHP 更新</label>
          </div>
          <label class="environment-search">搜索环境<input v-model="environmentSearch" type="search" placeholder="名称、版本或路径" /></label>
            <p v-if="catalogError || catalogRefreshStatus" class="php-update-status" :role="catalogError ? 'alert' : 'status'">{{ catalogError || catalogRefreshStatus }}</p>
          <RuntimeList v-if="visibleGroups.length" class="runtime-list full" role="list" aria-label="本机环境列表" :aria-busy="isScanning"
            :groups="visibleGroups" :artifacts="catalogArtifacts" :commands="phpCommands" :composer-commands="composerCommands" :default-id="defaultPhp?.id ?? null"
            :selected-id="selectedRuntime?.id ?? null" :pending-id="pendingRuntimeId" :changing-files="changingPhpFiles"
            :files-blocked="hasPendingPhpCleanup" :retained-ids="retainedIds" :upgrade-blocked="upgradeBlocked" :site-count="phpSiteCount" :running-site-count="runningPhpSiteCount"
            @select="selectRuntime" @change="requestPhpChange" @configure="openPhpConfig" @files="requestPhpFiles"
            @view-sites="viewRuntimeSites"
            @upgrade="(runtime, artifact, event) => requestPhpUpgrade(runtime, artifact, null, event)"
            @rollback="(runtime, target, event) => requestPhpUpgrade(runtime, null, target, event)" @retain="toggleVersionRetention" />
          <div v-else class="runtime-empty" role="status">
            <span>{{ isScanning ? '正在扫描环境…' : filter === 'php' && !environmentSearch ? '未发现 PHP。可下载或重新扫描。' : '当前筛选下没有环境。' }}</span>
            <button v-if="!isScanning && filter !== 'all' && runtimes.length" type="button" class="text-button" @click="filter = 'all'">查看全部</button>
          </div>
        </section>
      </template>

      <template v-else-if="activeView === 'sites'">
        <SiteManagement :service="service" :websites="websites" :runtimes="runtimes" :default-id="defaultPhp?.id ?? null"
          :servers="phpSites" :initial-runtime-id="sitesRuntimeId" :loading="phpSitesRefreshing" :error="phpSitesStatusError"
          :busy-site-ids="busySiteIds" :preview="!nativeRuntime" :describe-error="describeError"
          :config-revision="configRevision" :changed-ini-server-ids="changedIniServerIds"
          @configure="(runtime, event) => openPhpConfig(runtime, 'ini', event)"
          @configure-project="(runtime, event, project) => openPhpConfig(runtime, 'ini', event, project)"
          @manage-extension="(runtime, event, project, name) => openPhpConfig(runtime, 'extensions', event, project, name)"
          @refresh="phpServer.refresh(true)" @changed="refreshEnvironmentAndSites" @environment="viewEnvironment"
          @download="openPhpCatalog" @import="openPhpImport" @logs="openPhpServerLog" @open="phpServer.open"
          @stop="stopPhpSite" @start="phpServer.startSaved" @restart="phpServer.restart" @diagnose="phpServer.diagnose"
          @clear-filter="sitesRuntimeId = null" />
      </template>

      <template v-else-if="activeView === 'activity'">
        <section class="page-intro"><p class="eyebrow">AUDIT TRAIL</p><h2>活动日志</h2><p>记录环境状态与变更结果，不包含完整环境变量、Token 或原始命令输出。</p></section>
        <section class="panel full-activity-panel"><div class="panel-heading"><div><h2>最近操作</h2><span class="panel-subtitle">按时间倒序 · 仅本机</span></div><StatusPill label="日志正常" tone="success" /></div><ActivityList :activities="snapshot?.activities ?? []" /></section>
      </template>

    </main>
  </div>

  <ClientUpdateDialog v-if="clientUpdate.state.visible" :update="clientUpdate" :preview="!nativeRuntime" @close="closeClientUpdate" />
  <ConfirmDialog
    v-if="confirmChange"
    :runtime="confirmChange.runtime"
    :action="confirmChange.action"
    :commands="confirmChange.commands"
    :runtime-labels="runtimeLabels"
    :previous-bindings="commandBindings"
    :replaced-path="runtimes.find(({ id }) => id === confirmChange?.commands.replacedRuntimeId)?.path ?? null"
    :updating="confirmChange.updating"
    :sync-commands="activePhp.some(({ id }) => !phpCommands[id])"
    :busy="isApplying"
    :error="applyError"
    @cancel="cancelPhpChange"
    @confirm="applyPhpChange"
  />
  <PhpCatalogDialog
    :open="isCatalogOpen"
    :artifacts="catalogArtifacts"
    :runtimes="runtimes"
    :groups="groups"
    :loading="isCatalogLoading"
    :busy-artifact-id="catalogBusyArtifactId"
    :error="catalogError"
    :refresh-status="catalogRefreshStatus"
    @cancel="closePhpCatalog"
    @refresh="loadPhpCatalog(true)"
    @install="requestPhpInstall"
    @upgrade="(runtime, artifact) => requestPhpUpgrade(runtime, artifact, null)"
  />
  <PhpImportDialog v-if="isPhpImportOpen" :service="service" :runtimes="runtimes" :describe-error="describeError"
    @cancel="closePhpImport" @imported="phpImported" />
  <WebServerDiagnosticsDialog v-if="webDiagnosticsOpen" :diagnose="service.diagnoseWebServers" :preview="!nativeRuntime"
    :describe-error="describeError" @close="closeWebDiagnostics" />
  <PhpServerLogDialog v-if="phpServerLogId" :key="phpServerLogId" :server-id="phpServerLogId"
    :site-name="phpSites.find((site) => site.serverId === phpServerLogId)?.name" :read-log="service.readPhpServerLog" :preview="!nativeRuntime"
    :describe-error="describeError" @close="closePhpServerLog" />
  <PhpInstallConfirmDialog
    v-if="installPlan"
    :artifact="installPlan.artifact"
    :install-directory="installPlan.installDirectory"
    :busy="isInstalling || isCancellingInstall"
    :cancelling="isCancellingInstall"
    :error="installError"
    @cancel="cancelPhpInstall"
    @confirm="applyPhpInstall"
    @dismiss="dismissPhpInstall"
  />
  <PhpFilesConfirmDialog
    v-if="confirmFiles"
    :runtime="confirmFiles.runtime"
    :plan="confirmFiles.plan"
    :action="confirmFiles.action"
    :previous-bindings="commandBindings"
    :runtime-labels="runtimeLabels"
    :cleanup="Boolean(confirmFiles.cleanupOperationId)"
    :manual-removal="confirmFiles.manualRemoval"
    :sites-by-pid="plannedPhpSites"
    :saved-sites="filesPhpSites"
    :preserved-servers="preservedPhpServers"
    :loading="Boolean(confirmFiles.loading)"
    :busy="isApplying"
    :stale="isPhpFilePlanStale"
    :error="phpFilesError"
    @cancel="cancelPhpFiles"
    @confirm="applyPhpFiles"
    @select-removal="loadManualPhpFiles"
    @refresh="loadManualPhpFiles()"
  />
  <PhpUpgradeConfirmDialog v-if="upgrade" :runtime="upgrade.runtime" :plan="upgrade.plan" :retained="retainedIds.has(upgrade.runtime.id)"
    :previous-bindings="commandBindings" :runtime-labels="runtimeLabels"
    :sites="upgradePhpSites"
    :busy="isApplying" :error="upgradeError" @cancel="cancelPhpUpgrade" @confirm="applyPhpUpgrade" />
  <PhpConfigDrawer
    v-if="configRuntime"
    :key="configRuntime.id"
    :runtime="configRuntime"
    :project="configProject"
    :initial-extension="configExtension"
    @extensions-changed="configRevision++; refreshEnvironmentAndSites()"
    :service="service"
    :initial-tab="configTab"
    :needs-command-update="configRuntime.activation === 'active' && !phpCommands[configRuntime.id]"
    @close="closePhpConfig"
    @saved="phpConfigSaved"
  />
</template>
