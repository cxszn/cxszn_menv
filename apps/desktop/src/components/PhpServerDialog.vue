<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { phpSiteName, phpSitePathKey } from '../services/phpSiteFields';
import { savedPhpSitesForRuntime, type PhpServerState } from '../services/phpServer';
import { useSiteExtensionCheck, useSiteProjectEditor } from '../services/siteEditor';
import { availablePhpInstallations, phpInstallationLabel } from '../services/siteManagement';
import { frameworkLabels, isBlockedWebPort, phpVersionIniIsLegacy, type PhpVersionIni } from '../services/siteProject';
import type {
  PhpIniProject, PhpSite, PhpSiteDraft, PhpSiteExtensionReport, PhpSiteInspection, PhpSiteInspectionInput, RuntimeRecord,
} from '../types/runtime';
import PhpSiteExtensionResults from './PhpSiteExtensionResults.vue';

const props = defineProps<{
  runtimes: RuntimeRecord[];
  defaultId: string | null;
  sites: PhpSite[];
  servers: PhpServerState[];
  site: PhpSite | null;
  duplicateOf?: PhpSite | null | undefined;
  chooseDocroot: () => Promise<string | null>;
  inspectProject: (input: PhpSiteInspectionInput) => Promise<PhpSiteInspection>;
  checkExtensions: (input: PhpSiteInspectionInput) => Promise<PhpSiteExtensionReport>;
  chooseIni: () => Promise<string | null>;
  openIniDirectory: (runtimeId: string) => Promise<void>;
  configRevision?: number | undefined;
  changedIniServerIds?: Set<string> | undefined;
  suggestPort: (excludeSiteId?: string) => Promise<number>;
  busy: boolean;
  preview: boolean;
  error: { message: string; code?: string } | null;
  describeError: (error: unknown, fallback: string) => string;
}>();
const emit = defineEmits<{
  close: [];
  change: [];
  save: [draft: PhpSiteDraft, action: 'save' | 'start' | 'restart', versionIni: PhpVersionIni | null];
  open: [serverId: string];
  configure: [runtime: RuntimeRecord, event: MouseEvent];
  configureProject: [runtime: RuntimeRecord, event: MouseEvent, project: PhpIniProject];
  manageExtension: [runtime: RuntimeRecord, event: MouseEvent, project: PhpIniProject | null, name: string];
}>();
const dialog = ref<HTMLDialogElement | null>(null);
const rootInput = ref<HTMLInputElement | null>(null);
const chooseFolderButton = ref<HTMLButtonElement | null>(null);
const iniInput = ref<HTMLInputElement | null>(null);
const projectIniButton = ref<HTMLButtonElement | null>(null);
const extensionCheckButton = ref<HTMLButtonElement | null>(null);
const phpInput = ref<HTMLSelectElement | null>(null);
const portInput = ref<HTMLInputElement | null>(null);
const nameInput = ref<HTMLInputElement | null>(null);
const saveButton = ref<HTMLButtonElement | null>(null);
const launchButton = ref<HTMLButtonElement | null>(null);
const keepButton = ref<HTMLButtonElement | null>(null);
let lastAction: 'save' | 'start' | 'restart' = 'save';
let restoreProjectIniFocus = false;
let restoreExtensionCheckFocus = false;
const runtimes = computed(() => availablePhpInstallations(props.runtimes));
const seed = props.site ?? props.duplicateOf;
const initialRuntime = seed
  ? runtimes.value.find(({ id, path, version }) => !seed.bindingRemoved && id === seed.runtimeId && version === seed.version
    && path && phpSitePathKey(path) === phpSitePathKey(seed.executablePath))
  : runtimes.value.find(({ id }) => id === props.defaultId);
const runtimeId = ref(initialRuntime?.id ?? '');
const runtime = computed(() => runtimes.value.find(({ id }) => id === runtimeId.value));
const name = ref(seed?.name ?? '');
const port = ref<number | string>(props.site?.port ?? '');
const editedName = ref(Boolean(seed));
const protectPort = ref(Boolean(props.site));
const allowDuplicate = ref(Boolean(props.duplicateOf));
const recommended = ref<number | null>(null);
const choosing = ref(false);
const choosingIni = ref(false);
const openingIniDirectory = ref(false);
const suggesting = ref(false);
const dirty = ref(false);
const discardPending = ref(false);
const localError = ref('');
const suggestionError = ref('');
const active = computed(() => props.servers.filter(({ phase }) => phase === 'running' || phase === 'stopping'));
const running = computed(() => props.site && active.value.find((server) => server.siteId === props.site?.id));
const validPort = computed(() => typeof port.value === 'number' && Number.isInteger(port.value) && port.value >= 1024 && port.value <= 65535);
const portNumber = computed(() => validPort.value && typeof port.value === 'number' ? port.value : null);
const browserBlocked = computed(() => portNumber.value !== null && isBlockedWebPort(portNumber.value));
const {
  projectRoot, runDirectory, serverMode, iniMode, iniPath, suggestedIniPath, useSuggestedIni, projectIniSelected, projectIniAction,
  report, directories, detectedDirectory, inspectPending, inspectError, saveBlocked, startBlocked, input, refresh,
} = useSiteProjectEditor(seed ?? null, () => ({
  runtimeId: runtime.value?.id ?? null, port: portNumber.value, excludeSiteId: props.site?.id ?? null,
}), props.inspectProject, props.describeError, Boolean(props.site));
const directoryText = computed({
  get: () => runDirectory.value ?? detectedDirectory.value,
  set: (value) => { runDirectory.value = value; },
});
const iniRuntimeId = ref(runtimeId.value);
const versionIniPath = computed(() => report.value?.versionIniPath ?? runtime.value?.path?.replace(/[^\\/]+$/, 'php.ini'));
const legacyVersionIni = computed(() => phpVersionIniIsLegacy(runtime.value, report.value));
const versionIniMissing = computed(() => report.value && !report.value.versionIniExists);
const needsVersionIni = computed(() => projectIniAction.value === 'create' && (versionIniMissing.value || legacyVersionIni.value));
const executeLaravel = computed(() => serverMode.value === 'laravel'
  || (serverMode.value === 'auto' && report.value?.framework === 'laravel'));
const docroot = computed(() => report.value?.docroot ?? '');
const saved = computed(() => props.sites.filter(({ id }) => id !== props.site?.id));
const otherServers = computed(() => active.value.filter(({ siteId }) => siteId !== props.site?.id || !siteId));

function sameSite(entry: Pick<PhpSite, 'executablePath' | 'docroot'>) {
  return Boolean(runtime.value?.path && docroot.value.trim()
    && phpSitePathKey(runtime.value.path) === phpSitePathKey(entry.executablePath)
    && phpSitePathKey(docroot.value) === phpSitePathKey(entry.docroot));
}

const duplicate = computed(() => saved.value.find(sameSite) ?? otherServers.value.find(sameSite));
const originalBindingUnchanged = computed(() => Boolean(props.site && sameSite(props.site)));
const duplicateServer = computed(() => otherServers.value.find(sameSite));
const duplicateError = computed(() => props.error?.code === 'PHP_SITE_ALREADY_SAVED' || props.error?.code === 'PHP_SITE_ALREADY_RUNNING');
const blockedByDuplicate = computed(() => !allowDuplicate.value
  && Boolean((duplicate.value && !originalBindingUnchanged.value) || duplicateError.value));
const occupied = computed(() => saved.value.find((entry) => entry.port === port.value)
  ?? otherServers.value.find((server) => server.port === port.value));
const portConflict = computed(() => Boolean(occupied.value || props.error?.code === 'PHP_SERVER_PORT_IN_USE'));
const editingBindingProblem = computed(() => props.site && !runtime.value);
const controlsLocked = computed(() => props.busy || choosing.value || choosingIni.value);
const cannotSave = computed(() => controlsLocked.value || !runtime.value || !validPort.value
  || blockedByDuplicate.value || portConflict.value || browserBlocked.value || saveBlocked.value);
const cannotLaunch = computed(() => cannotSave.value || startBlocked.value);
const extensionInput = computed(() => {
  const selection = input.value;
  const directory = selection.runDirectory ?? detectedDirectory.value;
  if (!selection.projectRoot || !selection.runtimeId || !directory || !iniMode.value
    || (iniMode.value === 'custom' && !selection.iniPath)) return null;
  return { ...selection, runDirectory: directory, port: null };
});
const { state: extensionCheck, run: runExtensionCheck, cancel: cancelExtensionCheck } = useSiteExtensionCheck(
  () => extensionInput.value,
  () => [props.configRevision, runtime.value?.path, runtime.value?.version, iniMode.value === 'version' ? versionIniPath.value : null],
  props.checkExtensions, props.describeError,
);
const versionIniSiteCount = computed(() => runtime.value
  ? savedPhpSitesForRuntime(props.sites, runtime.value).filter(({ project }) => project?.iniMode === 'version').length
  : 0);
const extensionRestartNeeded = computed(() => running.value
  && (running.value.diagnostic || props.changedIniServerIds?.has(running.value.serverId)));
const extensionManagementTarget = computed<PhpIniProject | null | undefined>(() => {
  if (extensionCheck.value.phase !== 'ready' || !extensionCheck.value.report.iniPath) return;
  const checkedIni = phpSitePathKey(extensionCheck.value.report.iniPath);
  if (iniMode.value === 'version' && runtime.value?.path
    && checkedIni === phpSitePathKey(runtime.value.path.replace(/php\.exe$/i, 'php.ini'))) return null;
  if (iniMode.value === 'custom' && projectIniAction.value === 'edit' && report.value && checkedIni === phpSitePathKey(iniPath.value)) {
    const { projectRoot, runDirectory } = report.value;
    return { projectRoot, runDirectory };
  }
});

onMounted(() => {
  dialog.value?.showModal();
  const initialFocus = editingBindingProblem.value ? phpInput.value : seed ? nameInput.value : chooseFolderButton.value;
  initialFocus?.focus();
  void suggest(!protectPort.value);
  if (seed) void refresh();
});
onBeforeUnmount(() => dialog.value?.close());
defineExpose({ focusSave: () => (lastAction === 'save' ? saveButton.value : launchButton.value)?.focus() });

watch(projectRoot, (path) => {
  if (!editedName.value) name.value = path.trim() ? phpSiteName(path) : '';
});
watch([runtimeId, projectRoot, runDirectory], () => { allowDuplicate.value = false; resetError(); });
watch(() => props.configRevision, async () => {
  const restoreFocus = restoreProjectIniFocus;
  restoreProjectIniFocus = false;
  const checking = refresh();
  if (restoreExtensionCheckFocus) {
    await nextTick();
    extensionCheckButton.value?.focus();
    if (document.activeElement === extensionCheckButton.value) restoreExtensionCheckFocus = false;
  }
  if (!restoreFocus) return;
  await nextTick();
  const previousFocus = document.activeElement;
  await checking;
  await nextTick();
  if (dialog.value?.open && document.activeElement === previousFocus) (projectIniButton.value ?? iniInput.value)?.focus();
});
watch(() => props.error, (error) => {
  if (!error) return;
  if (error.code === 'PHP_SERVER_PORT_IN_USE') {
    void suggest(false);
    portInput.value?.focus();
  } else {
    (blockedByDuplicate.value ? rootInput.value : lastAction === 'save' ? saveButton.value : launchButton.value)?.focus();
  }
});

function resetError() {
  localError.value = '';
  emit('change');
}

async function requestClose() {
  if (controlsLocked.value) return;
  if (discardPending.value) return keepEditing();
  if (!dirty.value) {
    emit('close');
    return;
  }
  discardPending.value = true;
  await nextTick();
  keepButton.value?.focus();
}

async function stopWaitingForExtensions() {
  cancelExtensionCheck();
  await nextTick();
  extensionCheckButton.value?.focus();
}

function handleEscape() {
  if (extensionCheck.value.phase === 'pending') return stopWaitingForExtensions();
  return requestClose();
}

function manageExtension(name: string, event: MouseEvent) {
  const project = extensionManagementTarget.value;
  if (controlsLocked.value || project === undefined || !runtime.value) return;
  restoreExtensionCheckFocus = true;
  emit('manageExtension', runtime.value, event, project, name);
}

async function keepEditing() {
  discardPending.value = false;
  await nextTick();
  nameInput.value?.focus();
}

async function suggest(fill: boolean) {
  if (suggesting.value) return;
  suggesting.value = true;
  suggestionError.value = '';
  recommended.value = null;
  try {
    const choice = await props.suggestPort(props.site?.id);
    recommended.value = choice;
    if (fill && !protectPort.value) port.value = choice;
  } catch (cause) {
    suggestionError.value = props.describeError(cause, '无法推荐端口');
  } finally {
    suggesting.value = false;
  }
}

async function useRecommendation() {
  if (!recommended.value || recommended.value === port.value
    || saved.value.some((entry) => entry.port === recommended.value)
    || otherServers.value.some((server) => server.port === recommended.value)) await suggest(false);
  if (recommended.value !== null && recommended.value !== port.value) {
    port.value = recommended.value;
    protectPort.value = true;
    dirty.value = true;
    resetError();
  }
  await nextTick();
  portInput.value?.focus();
}

async function choose() {
  if (controlsLocked.value) return;
  choosing.value = true;
  try {
    const path = await props.chooseDocroot();
    if (path !== null) {
      dirty.value ||= path !== projectRoot.value;
      projectRoot.value = path;
      void refresh();
    }
  } catch (cause) {
    localError.value = props.describeError(cause, '无法选择网站根目录');
  } finally {
    choosing.value = false;
    await nextTick();
    rootInput.value?.focus();
  }
}

async function chooseIniFile() {
  if (controlsLocked.value) return;
  choosingIni.value = true;
  resetError();
  try {
    const path = await props.chooseIni();
    if (path !== null) {
      dirty.value ||= path !== iniPath.value;
      iniPath.value = path;
      iniRuntimeId.value = runtimeId.value;
      void refresh();
    }
  } catch (cause) {
    localError.value = props.describeError(cause, '无法选择站点 php.ini。');
  } finally {
    choosingIni.value = false;
    await nextTick();
    iniInput.value?.focus();
  }
}

function editVersionIni(event: MouseEvent) {
  if (!runtime.value) return;
  restoreProjectIniFocus = iniMode.value === 'custom';
  emit('configure', runtime.value, event);
}

function editProjectIni(event: MouseEvent) {
  if (controlsLocked.value || !runtime.value || !report.value || !projectIniAction.value || needsVersionIni.value) return;
  const { projectRoot, runDirectory } = report.value;
  restoreProjectIniFocus = true;
  emit('configureProject', runtime.value, event, { projectRoot, runDirectory });
}

async function openVersionIniDirectory() {
  if (!runtime.value || openingIniDirectory.value) return;
  openingIniDirectory.value = true;
  localError.value = '';
  try {
    await props.openIniDirectory(runtime.value.id);
  } catch (cause) {
    localError.value = props.describeError(cause, '无法打开 php.ini 所在目录');
  } finally {
    openingIniDirectory.value = false;
  }
}

function restoreRecommendedDirectory() {
  dirty.value ||= runDirectory.value !== null;
  runDirectory.value = null;
  void refresh();
}

async function allowAnotherPort() {
  allowDuplicate.value = true;
  resetError();
  await useRecommendation();
}

function save(action: 'save' | 'start' | 'restart') {
  if (discardPending.value || cannotSave.value || (action !== 'save' && cannotLaunch.value)) return;
  const checked = report.value;
  const installation = runtime.value;
  const selectedPort = portNumber.value;
  const selectedIniMode = iniMode.value;
  if (!checked || !installation || selectedPort === null || !selectedIniMode) return;
  const root = checked.projectRoot;
  const siteName = name.value.trim() || phpSiteName(root);
  if (/\p{Cc}/u.test(siteName) || Array.from(siteName).length > 80) {
    localError.value = '网站名称最多 80 个字符，且不能包含控制字符。';
    nameInput.value?.focus();
    return;
  }
  resetError();
  lastAction = action;
  emit('save', {
    id: props.site?.id ?? null, runtimeId: installation.id, name: siteName, docroot: checked.docroot, port: selectedPort,
    allowDuplicate: allowDuplicate.value || Boolean(duplicate.value && originalBindingUnchanged.value),
    project: {
      projectRoot: root, runDirectory: checked.runDirectory, framework: checked.framework,
      serverMode: serverMode.value, iniMode: selectedIniMode, iniPath: selectedIniMode === 'custom' ? iniPath.value.trim() : null,
    },
  }, action, selectedIniMode === 'version' ? checked : null);
}
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm site-editor" aria-labelledby="site-editor-title"
    aria-describedby="site-editor-scope" @cancel.prevent="handleEscape">
    <header class="site-editor-header">
      <h2 id="site-editor-title">{{ site ? '编辑网站' : duplicateOf ? '另开端口' : '新增网站' }}</h2>
      <p id="site-editor-scope" class="dialog-copy">仅监听 <code>127.0.0.1</code><template v-if="preview"> · 模拟预览</template></p>
    </header>
    <form class="site-editor-form" novalidate @submit.prevent @keydown.ctrl.enter.prevent="save(running ? 'restart' : 'start')"
      @input="dirty = true; discardPending = false" @change="dirty = true; discardPending = false">
      <div class="site-editor-body">
        <section class="site-editor-fields" aria-label="项目与本机地址">
          <div class="site-editor-field site-editor-wide">
            <label for="site-editor-docroot">项目根目录</label>
            <div class="manual-path-row">
              <input id="site-editor-docroot" ref="rootInput" v-model="projectRoot" required spellcheck="false" autocomplete="off"
                :disabled="controlsLocked" />
              <button ref="chooseFolderButton" class="button secondary" type="button" :disabled="controlsLocked" @click="choose">
                {{ choosing ? '选择中…' : '选择目录' }}
              </button>
            </div>
            <div v-if="projectRoot.trim()" class="site-editor-status">
              <p class="dialog-copy" role="status">
                {{ inspectPending ? '正在只读识别项目…' : report ? `识别结果 · ${frameworkLabels[report.framework] ?? report.framework}` : '' }}
              </p>
              <button class="text-button" type="button" :disabled="controlsLocked" @click="refresh">
                {{ inspectError ? '重试识别' : '重新识别' }}
              </button>
            </div>
          </div>
          <div class="site-editor-field site-editor-wide">
            <label for="site-editor-run-directory">相对运行目录</label>
            <div class="manual-path-row">
              <input id="site-editor-run-directory" v-model="directoryText" list="site-editor-directory-options" placeholder="例如 . 或 public"
                :disabled="controlsLocked" aria-describedby="site-editor-directory-help" spellcheck="false" autocomplete="off" />
              <datalist id="site-editor-directory-options">
                <option v-for="directory in directories" :key="directory" :value="directory" />
              </datalist>
              <button class="button secondary" type="button" :disabled="controlsLocked || !projectRoot.trim() || runDirectory === null"
                @click="restoreRecommendedDirectory">恢复推荐</button>
            </div>
            <p id="site-editor-directory-help" class="dialog-copy">
              {{ runDirectory === null ? '随项目识别推荐，可直接输入项目内的相对路径。' : '保留当前目录。输入 . 使用项目根目录。' }}
            </p>
            <p v-if="inspectError" class="inline-alert" role="alert">{{ inspectError }}</p>
          </div>
          <div class="site-editor-field">
            <label for="site-editor-name">网站名称</label>
            <div class="manual-path-row">
              <input id="site-editor-name" ref="nameInput" v-model="name" maxlength="80" autocomplete="off" :disabled="controlsLocked"
                @input="editedName = Boolean(name.trim()); resetError()" />
            </div>
          </div>
          <div class="site-editor-field">
            <label for="site-editor-port">端口（1024–65535）</label>
            <div class="manual-path-row">
              <input id="site-editor-port" ref="portInput" v-model.number="port" type="number" min="1024" max="65535" step="1" required
                :disabled="controlsLocked" :aria-invalid="Boolean(browserBlocked || portConflict || report?.portProblem || (port !== '' && !validPort))"
                @input="protectPort = true; resetError()" />
              <button class="button secondary" type="button" :disabled="controlsLocked || suggesting" @click="useRecommendation">
                {{ suggesting ? '正在推荐…' : recommended && recommended !== port ? `使用推荐端口 ${recommended}` : '使用推荐端口' }}
              </button>
            </div>
            <p v-if="browserBlocked" class="inline-alert" role="alert">端口 {{ port }} 受浏览器限制，请换用其他端口。</p>
            <p v-else-if="occupied" class="inline-alert" role="alert">端口 {{ port }} 已被「{{ occupied.name }}」使用。</p>
            <p v-else-if="report?.portProblem" class="inline-alert" role="alert">{{ report.portProblem }}</p>
            <p v-else-if="port !== '' && !validPort" class="inline-alert" role="alert">端口必须是 1024–65535 之间的整数。</p>
            <p v-if="suggestionError" class="dialog-copy" role="status">{{ suggestionError }}，可手动输入。</p>
          </div>
        </section>
        <section class="site-editor-fields" aria-label="PHP 与运行方式">
          <div class="site-editor-field site-editor-wide">
            <label for="site-editor-runtime">PHP 安装</label>
            <select id="site-editor-runtime" ref="phpInput" v-model="runtimeId" required :disabled="controlsLocked || !runtimes.length">
              <option value="" disabled>{{ runtimes.length ? '选择具体安装' : '没有可用的 PHP 安装' }}</option>
              <option v-for="entry in runtimes" :key="entry.id" :value="entry.id">
                {{ phpInstallationLabel(entry) }} · {{ entry.path }}
              </option>
            </select>
            <code v-if="runtime" class="site-editor-path">{{ runtime.path }}</code>
            <p v-else-if="editingBindingProblem" class="dialog-copy">
              原 PHP 安装已不可用，请重新选择。<code class="site-editor-path">{{ site?.executablePath }}</code>
            </p>
          </div>
          <div class="site-editor-field">
            <label for="site-editor-mode">运行模式</label>
            <select id="site-editor-mode" v-model="serverMode" :disabled="controlsLocked" @change="resetError">
              <option value="auto">自动</option>
              <option value="php">PHP 内置服务器</option>
              <option value="laravel">Laravel 开发服务器</option>
            </select>
            <p v-if="serverMode === 'auto' && report" class="dialog-copy">
              {{ executeLaravel ? 'Laravel 开发服务器' : 'PHP 内置服务器' }}
            </p>
          </div>
          <div class="site-editor-field">
            <label for="site-editor-ini-mode">PHP 配置来源</label>
            <select id="site-editor-ini-mode" v-model="iniMode" required :disabled="controlsLocked"
              @change="iniRuntimeId = runtimeId; resetError()">
              <option v-if="!iniMode" value="" disabled>旧版最小配置，请选择来源</option>
              <option value="version">PHP 版本配置</option>
              <option value="custom">网站独立配置</option>
            </select>
            <p v-if="iniMode && !runtime" class="dialog-copy">请先选择 PHP 安装。</p>
            <template v-else-if="iniMode === 'version' && runtime">
              <code v-if="versionIniPath" class="site-editor-path">{{ versionIniPath }}</code>
              <p v-if="runtime.source !== 'managed'" class="site-editor-warning">第三方原目录 · 外部安装，修改需额外确认。</p>
              <p v-else class="dialog-copy">使用此版本配置的网站会在重启后读取更改。</p>
              <p v-if="legacyVersionIni" class="site-editor-warning" role="status">旧版配置，待迁移</p>
              <div class="site-editor-status">
                <button class="text-button" type="button" aria-haspopup="dialog" :disabled="controlsLocked" @click="editVersionIni">
                  {{ versionIniMissing ? '创建 php.ini' : legacyVersionIni ? '处理旧版配置' : '编辑配置与扩展' }}
                </button>
                <button class="text-button" type="button" :disabled="controlsLocked || openingIniDirectory"
                  @click="openVersionIniDirectory">打开目录</button>
              </div>
            </template>
          </div>
          <p v-if="executeLaravel" class="site-editor-warning site-editor-wide">
            启动会执行项目的 Laravel 路由脚本。请确认项目来源可信。
            <code v-if="report?.laravelRouter" class="site-editor-path">{{ report.laravelRouter }}</code>
          </p>
          <div v-if="iniMode === 'custom'" class="site-editor-field site-editor-wide">
            <label for="site-editor-custom-ini">独立 php.ini 的绝对路径</label>
            <div class="manual-path-row">
              <input id="site-editor-custom-ini" ref="iniInput" v-model="iniPath" spellcheck="false" autocomplete="off"
                :disabled="controlsLocked" :aria-invalid="Boolean(report?.iniProblem)" aria-describedby="site-editor-ini-help"
                @input="iniRuntimeId = runtimeId; resetError()" />
              <button class="button secondary" type="button" :disabled="controlsLocked" @click="chooseIniFile">
                {{ choosingIni ? '选择中…' : '选择文件' }}
              </button>
            </div>
            <code v-if="iniPath" class="site-editor-path">{{ iniPath }}</code>
            <p id="site-editor-ini-help" class="dialog-copy">
              <template v-if="projectIniSelected">共用此项目配置的网站会在重启后读取更改。</template>
              <template v-else-if="(runDirectory ?? detectedDirectory) === '.'">项目根目录直接对外提供访问，请从项目外选择配置文件。</template>
              <template v-else-if="!iniPath">请使用项目内的安全子目录或选择已有的配置文件。</template>
            </p>
            <p v-if="iniPath && !projectIniSelected" class="site-editor-warning">自选路径 · 只读 · 请确认配置文件来源可信。</p>
            <div v-if="(!projectIniSelected && suggestedIniPath) || (runtime && projectIniAction)" class="site-editor-status">
              <button v-if="!projectIniSelected && suggestedIniPath" class="text-button" type="button" :disabled="controlsLocked"
                @click="useSuggestedIni(); dirty = true; iniRuntimeId = runtimeId; resetError()">使用推荐路径 <code>.cxszn_menv\php.ini</code></button>
              <button v-else-if="needsVersionIni" ref="projectIniButton" class="text-button" type="button" aria-haspopup="dialog"
                :disabled="controlsLocked" @click="editVersionIni">{{ legacyVersionIni ? '先处理旧版配置' : '先创建版本 php.ini' }}</button>
              <button v-else ref="projectIniButton" class="text-button" type="button" aria-haspopup="dialog" :disabled="controlsLocked" @click="editProjectIni">
                {{ projectIniAction === 'create' ? '从版本配置创建' : '编辑配置与扩展' }}
              </button>
            </div>
            <p v-if="iniPath && iniRuntimeId !== runtimeId" class="site-editor-warning">PHP 安装已变更，请检查独立配置中的扩展是否兼容。</p>
          </div>
          <p v-if="report?.iniProblem" class="inline-alert site-editor-wide" role="alert">
            {{ projectIniAction === 'create' ? '网站独立配置尚未创建。' : report.iniProblem }}
          </p>
          <section class="site-extension-check site-editor-wide" aria-labelledby="site-extension-title"
            @input.stop @change.stop @keydown.ctrl.enter.stop.prevent>
            <div class="site-extension-header">
              <h3 id="site-extension-title">Composer 扩展需求</h3>
              <button ref="extensionCheckButton" class="button secondary compact-button" type="button"
                aria-describedby="site-extension-scope" :disabled="controlsLocked || !extensionInput"
                :aria-disabled="extensionCheck.phase === 'pending'" @click="runExtensionCheck">
                {{ extensionCheck.phase === 'idle' ? '手动检查扩展需求' : extensionCheck.phase === 'pending' ? '正在检查…' : '重新检查扩展需求' }}
              </button>
              <button v-if="extensionCheck.phase === 'pending'" class="text-button" type="button" @click="stopWaitingForExtensions">取消等待</button>
            </div>
            <p id="site-extension-scope" class="dialog-copy">
              检查会启动所选 PHP，会加载所选 php.ini 及其配置的扩展。仅读取 Composer 依赖声明，不执行项目脚本。请先确认 PHP 和配置来源可信。
            </p>
            <p v-if="!site || dirty" class="site-editor-warning">
              未保存草稿 · 按当前表单检查，网站设置在保存后生效。
            </p>
            <p v-if="iniMode === 'version' && runtime" class="dialog-copy">
              PHP {{ runtime.version }} 版本配置 · {{ versionIniSiteCount }} 个已保存网站共用此配置。
            </p>
            <p v-else-if="iniMode === 'custom' && projectIniSelected" class="dialog-copy">
              网站独立配置 · 共用此文件的网站需重启才能读取修改。<template v-if="projectIniAction === 'create'">
                请先从版本配置创建独立文件。
              </template>
            </p>
            <p v-else-if="iniMode === 'custom' && iniPath" class="dialog-copy">
              自选配置 · 只读。请用外部编辑器维护该文件，或选择项目内的独立配置后再使用扩展管理。
            </p>
            <p v-if="extensionRestartNeeded" class="site-editor-warning" role="status">
              {{ running?.diagnostic ? '当前网站以诊断模式运行。下次正常启动时会加载保存的配置。' : '当前运行的网站仍使用旧配置，修改待重启。' }}
            </p>
            <p v-if="!extensionInput" class="dialog-copy">选择项目根目录、运行目录、PHP 安装和配置来源后可检查。</p>
            <p v-if="extensionCheck.phase === 'stale'" class="site-editor-warning" role="status">检查条件已变更，请按当前表单重新检查。</p>
            <p v-else-if="extensionCheck.phase === 'cancelled'" class="dialog-copy" role="status">已取消等待，可以重新检查。</p>
            <p v-else-if="extensionCheck.phase === 'pending'" class="dialog-copy" role="status">正在读取依赖声明并探测扩展…</p>
            <p v-else-if="extensionCheck.phase === 'error'" class="inline-alert" role="alert">{{ extensionCheck.message }}</p>
            <PhpSiteExtensionResults v-else-if="extensionCheck.phase === 'ready'" :report="extensionCheck.report"
              :can-manage="extensionManagementTarget !== undefined && !controlsLocked" @manage="manageExtension" />
          </section>
          <div v-if="blockedByDuplicate" class="php-site-duplicate site-editor-wide" role="status">
            <p>{{ duplicate ? `「${duplicate.name}」已使用此 PHP 安装和网站目录（端口 ${duplicate.port}）。` : error?.message }}</p>
            <button v-if="duplicateServer" class="button secondary compact-button" type="button"
              :disabled="controlsLocked || duplicateServer.opening || duplicateServer.phase === 'stopping'"
              @click="emit('open', duplicateServer.serverId)">打开已有网站</button>
            <button class="button ghost compact-button" type="button" :disabled="controlsLocked || suggesting" @click="allowAnotherPort">另开端口</button>
            <p v-if="duplicateServer?.error" role="alert">{{ duplicateServer.error }}</p>
            <p v-else-if="preview && duplicateServer?.opened">已模拟打开地址</p>
          </div>
        </section>
        <dl v-if="portNumber !== null || report" class="site-editor-summary" aria-label="生效配置">
          <div v-if="portNumber !== null"><dt>本机地址</dt><dd>http://127.0.0.1:{{ port }}</dd></div>
          <div v-if="runtime"><dt>PHP</dt><dd>{{ phpInstallationLabel(runtime) }}</dd></div>
          <div v-if="report"><dt>实际访问目录</dt><dd>{{ report.docroot }}</dd></div>
          <div v-if="report"><dt>入口</dt><dd>{{ report.entry ?? '未检测到' }}</dd></div>
          <div v-if="report?.phpRequirement"><dt>PHP 版本约束</dt><dd>{{ report.phpRequirement }}<template v-if="report.phpCompatible !== null"> · {{ report.phpCompatible ? '兼容' : '不匹配' }}</template></dd></div>
          <div v-if="report?.composerReady != null"><dt>Composer 依赖</dt><dd>{{ report.composerReady ? '已就绪' : '未检测到自动加载文件' }}</dd></div>
        </dl>
        <div v-if="report?.blockers.length || report?.warnings.length" class="site-editor-diagnostics">
          <p v-if="report.blockers.length" class="inline-alert" role="status">
            启动受阻。{{ report.blockers[0] }}<template v-if="!cannotSave">可先仅保存。</template>
          </p>
          <p v-else class="site-editor-warning">提示 · {{ report.warnings[0] }}</p>
          <details v-if="report.blockers.length + report.warnings.length > 1">
            <summary>查看全部 {{ report.blockers.length + report.warnings.length }} 项诊断</summary>
            <ul>
              <li v-for="message in report.blockers" :key="message">启动受阻 · {{ message }}</li>
              <li v-for="message in report.warnings" :key="message">提示 · {{ message }}</li>
            </ul>
          </details>
        </div>
      </div>
      <footer class="site-editor-footer">
        <p v-if="localError || (error && !blockedByDuplicate)" class="inline-alert" role="alert">{{ localError || error?.message }}</p>
        <div v-if="discardPending" class="dialog-actions web-dialog-actions">
          <p class="dialog-copy" role="status">放弃尚未保存的更改？</p>
          <button ref="keepButton" class="button secondary" type="button" @click="keepEditing">继续编辑</button>
          <button class="button ghost" type="button" @click="emit('close')">放弃更改</button>
        </div>
        <div v-else class="dialog-actions web-dialog-actions">
          <p v-if="busy" class="dialog-copy" role="status">正在检查网站配置…</p>
          <button class="button ghost" type="button" :disabled="controlsLocked" @click="requestClose">取消</button>
          <button ref="saveButton" class="button secondary" type="button" :disabled="cannotSave" @click="save('save')">
            {{ running ? '仅保存（下次生效）' : '仅保存' }}
          </button>
          <button ref="launchButton" class="button primary" type="button" :disabled="cannotLaunch" @click="save(running ? 'restart' : 'start')">
            {{ running ? '保存并重启' : '保存并启动' }}
          </button>
        </div>
      </footer>
    </form>
  </dialog>
</template>

<style scoped src="./PhpServerDialog.css"></style>
