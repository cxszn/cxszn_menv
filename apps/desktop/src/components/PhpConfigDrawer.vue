<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, shallowRef } from 'vue';
import {
  getPhpIniExtensions, togglePhpIniExtension, updatePhpIniText, validatePhpIni,
  type PhpIniExtension, type PhpIniValidationResult,
} from '../services/phpIni';
import { TauriRuntimeError } from '../services/tauriRuntimeService';
import type { PhpIniProject, PhpIniResult, RuntimeRecord, RuntimeService } from '../types/runtime';
import PhpIniConfirmationDialog from './PhpIniBackupConfirmDialog.vue';
import { getPhpIniDifferences, phpIniSaveInput, type IniCreation, type LegacyIniChoice } from './phpIniDrawerState';

type Tab = 'extensions' | 'ini';
type BusyAction = 'read' | 'plan' | 'backup' | 'save';
type SaveMode = 'edit' | 'create' | 'keep-local' | 'migrate';
type Confirmation =
  | { kind: 'discard' }
  | { kind: 'reload' }
  | { kind: 'unlock' }
  | { kind: 'legacy' }
  | { kind: 'backup'; planId: string; sourcePath: string; sourceSha256: string }
  | { kind: 'save'; planId: string; targetPath: string; mode: SaveMode };

const props = defineProps<{
  runtime: RuntimeRecord;
  service: RuntimeService;
  project?: PhpIniProject | null;
  initialTab?: Tab;
  needsCommandUpdate?: boolean;
}>();
const emit = defineEmits<{ close: []; saved: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);
const searchField = ref<HTMLInputElement | null>(null);
const editor = ref<HTMLTextAreaElement | null>(null);
const createActions = ref<HTMLDivElement | null>(null);
const extensionTab = ref<HTMLButtonElement | null>(null);
const iniTab = ref<HTMLButtonElement | null>(null);

const source = shallowRef<PhpIniResult | null>(null);
const draft = ref('');
const baseline = ref('');
const tab = ref<Tab>(props.initialTab ?? 'extensions');
const search = ref('');
const onlyEnabled = ref(false);
const busy = ref<BusyAction | null>(null);
const pending = shallowRef<Confirmation | null>(null);
const validation = shallowRef<PhpIniValidationResult | null>(null);
const refreshRequired = ref(false);
const externalConfirmed = ref(false);
const creating = ref<IniCreation | null>(null);
const legacyChoice = ref<LegacyIniChoice | null>(null);
const openingDirectory = ref(false);
const error = ref('');
const status = ref('');
const backupPath = ref<string | null>(null);
let unmounted = false;

const version = computed(() => 'PHP ' + props.runtime.version);
const sourceLabels = { managed: 'MEnv 安装', manual: '手动导入', 'detected-unmanaged': '第三方检测' };
const external = computed(() => !props.project && props.runtime.source !== 'managed');
const legacy = computed(() => props.project ? null : source.value?.legacy);
const template = computed(() => source.value?.template);
const templateName = computed(() => template.value?.path.split(/[\\/]/).at(-1));
const projectCreate = computed(() => Boolean(props.project && source.value && !source.value.path));
const legacyConflict = computed(() => Boolean(legacy.value && source.value?.path
  && source.value.sourceSha256 !== legacy.value.sha256));
const legacyDifferences = computed(() => getPhpIniDifferences(legacy.value?.content ?? '', source.value?.content ?? ''));
const hasEdits = computed(() => creating.value !== null || draft.value !== baseline.value);
const canEdit = computed(() => Boolean(source.value?.targetPath && !source.value.truncated && !legacy.value
  && (source.value.path || creating.value) && (!external.value || externalConfirmed.value)));
const saveInput = computed(() => phpIniSaveInput(source.value, {
  draft: draft.value, creating: projectCreate.value ? 'template' : creating.value, external: external.value,
  externalConfirmed: externalConfirmed.value, legacyChoice: legacyChoice.value,
}));
const canSave = computed(() => canEdit.value && Boolean(saveInput.value) && !busy.value && !refreshRequired.value);
const scopeHint = computed(() => props.project
  ? '仅写入当前项目的 .cxszn_menv\\php.ini。提交到版本库会共享此配置，使用此文件的网站需重启后才会应用更改。'
  : '修改会影响此版本的命令行和使用版本配置的网站。请重启相关网站并重新运行 PHP 命令。');
const extensions = computed(() => getPhpIniExtensions(draft.value, source.value?.extensions ?? [], source.value?.extensionDir ?? ''));
const activeCount = computed(() => extensions.value.filter(({ active }) => active).length);
const filtered = computed(() => {
  const query = search.value.trim().toLowerCase();
  return extensions.value.filter((extension) => (!onlyEnabled.value || extension.active)
    && (extension.name.includes(query) || extension.fileName?.toLowerCase().includes(query)));
});
const editorText = computed({
  get: () => draft.value.replace(/\r\n?/g, '\n'),
  set: (text: string) => {
    if (canEdit.value && !busy.value) editDraft(updatePhpIniText(draft.value, text));
  },
});

const confirmation = computed(() => {
  const current = pending.value;
  switch (current?.kind) {
    case 'backup':
      return {
        title: '备份 ' + version.value + ' 的 php.ini？',
        description: 'MEnv 会复制当前配置到备份目录。源文件发生变化时，需要重新生成计划。单个备份文件上限为 4 MiB。',
        confirmLabel: busy.value ? '备份中…' : '确认备份',
        sourcePath: current.sourcePath,
        sourceSha256: current.sourceSha256,
      };
    case 'save': {
      const create = current.mode === 'create';
      const origin = create && (props.project || creating.value === 'template') ? template.value : null;
      return {
        title: current.mode === 'keep-local' || current.mode === 'migrate' ? '确认处理旧版 php.ini？'
          : `${create ? '创建' : '保存'}${props.project ? '网站独立配置' : ' ' + version.value + ' 的 php.ini'}？`,
        description: (props.project
          ? (create ? '复制当前 PHP 版本配置的原文。' : '备份项目内的原文件后保存更改。')
          : current.mode === 'keep-local' ? '沿用安装目录的配置，并将旧版 AppData 文件改名保留。'
          : current.mode === 'migrate' ? (source.value?.path ? '先备份安装目录的配置，再写入旧版内容。旧版 AppData 文件会改名保留。'
            : '在安装目录创建 php.ini，写入旧版内容。旧版 AppData 文件会改名保留。')
            : create ? '将当前草稿保存为安装目录的 php.ini。' : '先备份当前配置，再写入安装目录的原文件。')
          + (external.value && current.mode !== 'keep-local' ? '这也可能影响依赖此 PHP 安装的其他程序。' : '') + scopeHint.value,
        confirmLabel: busy.value ? '保存中…' : current.mode === 'keep-local' ? '确认沿用'
          : current.mode === 'migrate' ? '确认迁移' : current.mode === 'create' ? '确认创建' : '确认保存',
        cancelLabel: legacy.value ? '返回对比' : '取消',
        sourcePath: origin?.path ?? null,
        sourceLabel: props.project ? '复制来源（版本配置）' : '草稿来源（安装包模板）',
        sourceSha256: origin && saveInput.value?.content === origin.content ? origin.sha256 : source.value?.sourceSha256 ?? null,
        targetPath: current.targetPath,
        targetLabel: current.mode === 'keep-local' ? '沿用的安装目录配置' : '写入路径',
        legacyPath: legacy.value?.path ?? null,
      };
    }
    case 'legacy':
      return {
        title: '核对旧版 php.ini',
        description: legacyConflict.value ? '两份配置存在差异。请选择要使用的版本。' : source.value?.path
          ? '两份配置内容一致。可以沿用安装目录的文件，并将旧版 AppData 文件改名保留。'
          : '安装目录缺少 php.ini。可以将旧版 AppData 的内容迁移到安装目录，旧文件会改名保留。',
        confirmLabel: busy.value ? '正在生成计划…' : '查看处理计划',
        confirmDisabled: !saveInput.value || refreshRequired.value,
        targetPath: source.value?.targetPath ?? null,
        targetLabel: source.value?.path ? '安装目录配置' : '安装目录配置（缺失）',
        legacyPath: legacy.value?.path ?? null,
        error: error.value,
      };
    case 'unlock':
      return {
        title: '允许本次编辑外部 php.ini？',
        description: (source.value?.path
          ? '确认后可以编辑。保存时会先备份，再写入外部 PHP 安装目录的原文件。'
          : '确认后可以在外部 PHP 安装目录创建新配置。')
          + '这可能影响使用此 PHP 安装的其他程序。',
        cancelLabel: '保持只读',
        confirmLabel: '允许本次编辑',
        targetPath: source.value?.targetPath ?? null,
        targetLabel: '外部配置路径',
      };
    case 'discard':
      return {
        title: '放弃未保存的配置更改？',
        description: '扩展勾选和 php.ini 草稿中的更改都会丢失。',
        cancelLabel: '继续编辑',
        confirmLabel: '放弃更改',
      };
    case 'reload':
      return {
        title: '重新读取 php.ini？',
        description: '从磁盘重新读取配置会丢弃当前草稿。',
        cancelLabel: '保留草稿',
        confirmLabel: '重新读取',
      };
  }
});

async function readConfiguration(keepStatus = false) {
  busy.value = 'read';
  error.value = '';
  validation.value = null;
  if (!keepStatus) {
    status.value = '';
    backupPath.value = null;
  }
  try {
    const result = await props.service.readPhpIni(props.runtime.id, props.project ?? undefined);
    if (Boolean(result.project) !== Boolean(props.project)) throw new Error('返回的配置范围与请求不一致。');
    source.value = result;
    baseline.value = result.content;
    draft.value = result.content;
    externalConfirmed.value = false;
    creating.value = null;
    legacyChoice.value = null;
    refreshRequired.value = false;
  } catch (failure) {
    reportError(failure, '读取 PHP 配置失败');
    refreshRequired.value = true;
  } finally {
    busy.value = null;
  }
}

function reportError(failure: unknown, context: string) {
  if (failure instanceof TauriRuntimeError) {
    if (failure.code === 'PLAN_STALE') {
      refreshRequired.value = true;
      error.value = context + '。磁盘上的配置已变化，可保留草稿或重新读取。';
      return;
    }
    if (failure.code === 'INI_RECOVERY_REQUIRED') refreshRequired.value = true;
    error.value = context + '。' + failure.message + '（' + failure.code + '）'
      + (failure.nextActions.length ? ' ' + failure.nextActions.join(' ') : '');
  } else {
    error.value = failure instanceof Error ? context + '。' + failure.message : context + '。';
  }
}

function editDraft(text: string) {
  draft.value = text;
  validation.value = null;
  status.value = '';
  backupPath.value = null;
}

function setExtension(extension: PhpIniExtension, enabled: boolean, event?: Event) {
  if (!canEdit.value || busy.value || !source.value) return;
  const updated = togglePhpIniExtension(draft.value, extension, source.value.extensionDir, enabled);
  if (updated !== draft.value) {
    editDraft(updated);
  } else {
    if (event) (event.target as HTMLInputElement).checked = Boolean(extension.active);
    if (enabled) validateDraft();
  }
}

function validateDraft() {
  const result = validatePhpIni(draft.value, source.value?.truncated);
  validation.value = result;
  return result.valid;
}

async function focusDiagnostic(line: number) {
  tab.value = 'ini';
  await nextTick();
  if (!editor.value) return;
  const lines = editorText.value.split('\n');
  const prefix = lines.slice(0, line - 1).join('\n');
  const start = line > 1 ? prefix.length + 1 : 0;
  editor.value.focus();
  editor.value.setSelectionRange(start, start + (lines[line - 1]?.length ?? 0));
  editor.value.scrollTop = Math.max(0, line - 3) * parseFloat(getComputedStyle(editor.value).lineHeight);
}

async function planOperation(kind: 'save' | 'backup') {
  if (!source.value || busy.value || refreshRequired.value) return;
  const handlingLegacy = pending.value?.kind === 'legacy' && kind === 'save';
  if (pending.value && !handlingLegacy) return;
  const input = saveInput.value;
  if (kind === 'save' && (!input || (!handlingLegacy && !projectCreate.value && (!canSave.value || !validateDraft())))) return;
  if (kind === 'backup' && (props.project || !source.value.path)) return;
  busy.value = 'plan';
  error.value = '';
  status.value = '';
  backupPath.value = null;
  try {
    if (kind === 'save' && input) {
      const mode: SaveMode = handlingLegacy ? (legacyChoice.value === 'local' ? 'keep-local' : 'migrate')
        : source.value.path ? 'edit' : 'create';
      const file = creating.value === 'blank' ? { ...source.value, template: null } : source.value;
      const plan = await props.service.planPhpIniSave(file, input.content, input.options);
      if (unmounted) props.service.cancelPhpIniSave(plan.planId);
      else pending.value = { kind, ...plan, mode };
    } else if (kind === 'backup') {
      const plan = await props.service.planPhpIniBackup(props.runtime.id);
      if (unmounted) props.service.cancelPhpIniBackup(plan.planId);
      else pending.value = { kind, ...plan };
    }
  } catch (failure) {
    reportError(failure, kind === 'save' ? '无法生成保存计划' : '无法生成备份计划');
  } finally {
    busy.value = null;
  }
}

function cancelConfirmation(returnToLegacy = false) {
  if (busy.value) return;
  const current = pending.value;
  if (current?.kind === 'save') props.service.cancelPhpIniSave(current.planId);
  if (current?.kind === 'backup') props.service.cancelPhpIniBackup(current.planId);
  pending.value = returnToLegacy && legacy.value && current?.kind === 'save' ? { kind: 'legacy' } : null;
}

async function applyConfirmation() {
  const current = pending.value;
  if (!current || busy.value) return;
  if (current.kind === 'unlock') {
    externalConfirmed.value = true;
    pending.value = null;
    await nextTick();
    if (!source.value?.path) createActions.value?.querySelector('button')?.focus();
    else (tab.value === 'ini' ? editor.value : extensionTab.value)?.focus();
    return;
  }
  if (current.kind === 'legacy') {
    await planOperation('save');
    return;
  }
  if (current.kind === 'discard' || current.kind === 'reload') {
    pending.value = null;
    if (current.kind === 'discard') emit('close');
    else await readConfiguration();
    return;
  }

  busy.value = current.kind;
  try {
    if (current.kind === 'backup') {
      const result = await props.service.applyPhpIniBackup(current.planId);
      backupPath.value = result.backupPath;
      status.value = '备份已创建并校验';
    } else {
      const result = await props.service.applyPhpIniSave(current.planId);
      backupPath.value = result.backupPath;
      status.value = props.project ? '网站独立配置已保存，重启网站后生效。'
        : current.mode === 'keep-local' ? '已沿用安装目录的配置，旧配置已归档。'
        : current.mode === 'migrate' ? '已迁移 php.ini，旧配置已归档。'
          : current.mode === 'create' ? '已创建 php.ini。' : '已保存并验证备份。';
      baseline.value = draft.value;
      externalConfirmed.value = false;
      creating.value = null;
      pending.value = null;
      emit('saved');
      await readConfiguration(true);
    }
  } catch (failure) {
    reportError(failure, current.kind === 'backup' ? '备份未完成' : '保存未完成');
  } finally {
    busy.value = null;
    cancelConfirmation();
  }
}

function viewLegacy() {
  error.value = '';
  externalConfirmed.value = false;
  legacyChoice.value = legacyConflict.value ? null : source.value?.path ? 'local' : 'legacy';
  pending.value = { kind: 'legacy' };
}

async function openDirectory() {
  if (openingDirectory.value) return;
  openingDirectory.value = true;
  error.value = '';
  try {
    await props.service.openPhpIniDirectory(props.runtime.id);
  } catch (failure) {
    reportError(failure, '无法打开 PHP 安装目录');
  } finally {
    openingDirectory.value = false;
  }
}

async function createConfiguration(origin: IniCreation) {
  creating.value = origin;
  editDraft(origin === 'template' ? template.value?.content ?? '' : '');
  tab.value = 'ini';
  await nextTick();
  editor.value?.focus();
}

function requestClose() {
  if (pending.value || (busy.value && busy.value !== 'read')) return;
  if (hasEdits.value) pending.value = { kind: 'discard' };
  else emit('close');
}

function requestReload() {
  if (busy.value || pending.value) return;
  if (hasEdits.value) pending.value = { kind: 'reload' };
  else void readConfiguration();
}

function moveTab(event: KeyboardEvent) {
  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
  event.preventDefault();
  const next = event.key === 'Home' ? 'extensions'
    : event.key === 'End' || tab.value === 'extensions' ? 'ini' : 'extensions';
  tab.value = next;
  (next === 'extensions' ? extensionTab.value : iniTab.value)?.focus();
}

function handleKeys(event: KeyboardEvent) {
  if (pending.value || event.isComposing) return;
  const key = event.key.toLowerCase();
  if ((event.ctrlKey || event.metaKey) && key === 's') {
    event.preventDefault();
    if (canSave.value) void planOperation('save');
  } else if (tab.value === 'extensions' && ((event.ctrlKey && key === 'f')
    || (key === '/' && !(event.target instanceof HTMLInputElement)))) {
    event.preventDefault();
    searchField.value?.focus();
  }
}

onMounted(() => {
  dialog.value?.showModal();
  void readConfiguration();
});
onBeforeUnmount(() => {
  unmounted = true;
  cancelConfirmation();
  dialog.value?.close();
});
</script>

<template>
  <dialog
    ref="dialog"
    class="php-config"
    aria-labelledby="php-config-title"
    @click.self="requestClose"
    @cancel.prevent="requestClose"
    @keydown="handleKeys"
  >
    <div class="config-layout">
      <header class="config-header">
        <div class="config-heading">
          <div>
            <h2 id="php-config-title">{{ project ? '网站独立配置与扩展' : version + ' 扩展与 php.ini' }}</h2>
            <span class="config-meta"><template v-if="project">{{ version }} · </template>{{ sourceLabels[runtime.source] }} · {{ runtime.architecture }}<template v-if="runtime.ts"> · {{ runtime.ts.toUpperCase() }}</template></span>
          </div>
          <span v-if="hasEdits" class="config-dirty" role="status">未保存更改</span>
          <button type="button" class="icon-button" aria-label="关闭 PHP 配置" :disabled="Boolean(busy && busy !== 'read')" autofocus @click="requestClose">×</button>
        </div>
        <div class="config-location">
          <div v-if="source" class="config-path">
            <span class="config-meta">{{ project ? '项目配置' : '安装目录配置' }}{{ source.path ? '' : '（缺失）' }}</span>
            <code :title="source.path ?? source.targetPath">{{ source.path ?? source.targetPath }}</code>
          </div>
          <div class="config-location-actions">
            <button v-if="!project && runtime.path" type="button" class="text-button" :disabled="openingDirectory || Boolean(busy)" @click="openDirectory">打开所在目录</button>
            <button type="button" class="text-button" :disabled="Boolean(busy)" @click="requestReload">重新读取</button>
          </div>
        </div>
        <p v-if="source" class="config-message scope-hint">{{ scopeHint }}</p>
        <p v-if="!project && needsCommandUpdate" class="config-message scope-hint">请在「环境管理」点击「更新命令」，让旧版 MEnv 命令使用安装目录的配置。</p>
        <div v-if="legacy" class="config-notice">
          <span>有旧版 AppData 配置待处理。处理后可编辑安装目录的配置。</span>
          <button type="button" class="text-button" :disabled="Boolean(busy) || refreshRequired" @click="viewLegacy">核对旧配置…</button>
        </div>
        <div v-else-if="source && external" class="config-notice config-external">
          <span>{{ externalConfirmed ? '本次编辑已启用，保存会写入外部 PHP 安装目录。' : '第三方配置只读，文件可被外部程序修改。' }}</span>
          <button v-if="!externalConfirmed" type="button" class="text-button" :disabled="!source.targetPath || source.truncated || Boolean(busy) || refreshRequired" @click="pending = { kind: 'unlock' }">启用本次编辑…</button>
        </div>
        <p v-if="creating === 'template'" class="config-message scope-hint">草稿来源 <code>{{ templateName }}</code></p>
        <div v-if="source && (source.path || creating)" class="config-tabs" role="tablist" aria-label="PHP 配置视图" @keydown="moveTab">
          <button
            id="php-ext-tab"
            ref="extensionTab"
            type="button"
            role="tab"
            aria-controls="php-ext-panel"
            :aria-selected="tab === 'extensions'"
            :tabindex="tab === 'extensions' ? 0 : -1"
            @click="tab = 'extensions'"
          >扩展</button>
          <button
            id="php-ini-tab"
            ref="iniTab"
            type="button"
            role="tab"
            aria-controls="php-ini-panel"
            :aria-selected="tab === 'ini'"
            :tabindex="tab === 'ini' ? 0 : -1"
            @click="tab = 'ini'"
          >php.ini</button>
        </div>
      </header>

      <section class="config-body" :aria-busy="busy === 'read'">
        <p v-if="!source && busy === 'read'" class="config-message" role="status">正在读取 PHP 配置…</p>
        <div v-if="projectCreate" class="config-empty">
          <h3>项目内尚无 php.ini</h3>
          <p class="config-message">{{ template ? '可以复制当前 PHP 版本的配置，创建后即可编辑。' : '当前 PHP 版本缺少 php.ini。请先初始化版本配置，再创建网站独立配置。' }}</p>
          <button v-if="template" type="button" class="button primary" :disabled="!saveInput || Boolean(busy) || refreshRequired"
            @click="planOperation('save')">从版本配置创建…</button>
        </div>
        <div v-else-if="source && !source.path && !creating" class="config-empty">
          <h3>安装目录未找到 php.ini</h3>
          <p class="config-message">{{ legacy ? '可核对并迁移旧配置。' : template ? '可以从安装包模板载入草稿，也可从空白开始。' : '安装目录未找到可用模板，可以新建空白草稿。' }}</p>
          <div v-if="!legacy && (!external || externalConfirmed)" ref="createActions" class="config-create-actions">
            <button v-if="template" type="button" class="button primary"
              :disabled="!source.targetPath || Boolean(busy) || refreshRequired" @click="createConfiguration('template')">使用 {{ templateName }}…</button>
            <button type="button" class="button secondary"
              :disabled="!source.targetPath || Boolean(busy) || refreshRequired" @click="createConfiguration('blank')">创建空白 php.ini…</button>
          </div>
        </div>
        <div v-else-if="source && tab === 'extensions'" id="php-ext-panel" role="tabpanel" aria-labelledby="php-ext-tab">
          <div v-if="extensions.length" class="extension-tools">
            <input ref="searchField" v-model="search" type="search" aria-label="搜索扩展名" placeholder="搜索扩展名" />
            <label class="extension-filter"><input v-model="onlyEnabled" type="checkbox" />仅看已勾选</label>
            <span class="config-meta" aria-live="polite">已勾选 {{ activeCount }} / {{ extensions.length }}</span>
          </div>
          <ul v-if="filtered.length" class="extension-list">
            <li v-for="extension in filtered" :key="extension.name">
              <label class="extension-option">
                <input
                  type="checkbox"
                  :checked="Boolean(extension.active)"
                  :disabled="!canEdit || Boolean(busy) || (!extension.fileName && !extension.active)"
                  @change="setExtension(extension, !extension.active, $event)"
                  @keyup.enter.prevent="setExtension(extension, !extension.active)"
                />
                <span class="extension-label">
                  <code>{{ extension.name }}</code>
                  <span v-if="extension.active > 1" class="config-note">重复声明</span>
                  <span v-if="extension.customPath" class="config-note">自定义路径</span>
                  <span v-else-if="!extension.fileName" class="config-note">本地 ext 中无同名 DLL</span>
                </span>
                <code v-if="extension.fileName" class="config-meta extension-file">{{ extension.fileName }}</code>
              </label>
            </li>
          </ul>
          <p v-else class="config-message">{{ extensions.length ? '没有符合筛选条件的扩展。' : '本地 ext 中未发现 PHP 扩展 DLL。' }}</p>
        </div>
        <div v-else-if="source" id="php-ini-panel" class="ini-panel" role="tabpanel" aria-labelledby="php-ini-tab">
          <textarea
            ref="editor"
            aria-label="php.ini 配置文本"
            v-model="editorText"
            :readonly="!canEdit || Boolean(busy)"
            placeholder="输入 php.ini 配置"
            spellcheck="false"
            autocapitalize="off"
            wrap="off"
          />
        </div>
      </section>

      <footer class="config-footer">
        <div class="config-messages">
          <div v-if="error" class="config-feedback" role="alert">{{ error }}</div>
          <div v-if="busy === 'plan'" class="config-feedback" role="status">正在生成计划…</div>
          <div v-if="status" class="config-feedback" role="status">{{ status }}<code v-if="backupPath">{{ backupPath }}</code></div>
          <div v-if="validation" class="config-feedback" :class="{ 'has-error': !validation.valid }" role="status">
            {{ validation.valid ? '格式检查通过' : '格式检查未通过' }}
            <ul v-if="validation.diagnostics.length" class="config-diagnostics">
              <li v-for="diagnostic in validation.diagnostics" :key="diagnostic.code + '-' + diagnostic.line">
                <button v-if="diagnostic.line" type="button" class="text-button" @click="focusDiagnostic(diagnostic.line)">第 {{ diagnostic.line }} 行</button>
                {{ diagnostic.message }}
              </li>
            </ul>
          </div>
        </div>
        <div class="config-actions">
          <button v-if="source?.path || creating" type="button" class="button secondary" :disabled="Boolean(busy)" @click="validateDraft">验证格式</button>
          <button v-if="!project && source?.path && tab === 'ini'" type="button" class="button secondary"
            :disabled="Boolean(busy) || refreshRequired" @click="planOperation('backup')">备份当前文件…</button>
          <button type="button" class="button ghost close-button" :disabled="Boolean(busy && busy !== 'read')" @click="requestClose">关闭</button>
          <button v-if="!projectCreate" type="button" class="button primary" :disabled="!canSave" @click="planOperation('save')">{{ creating ? '查看创建计划…' : '保存配置…' }}</button>
        </div>
      </footer>
    </div>
  </dialog>

  <PhpIniConfirmationDialog
    v-if="confirmation && pending"
    :key="pending.kind"
    :class="{ 'ini-legacy-dialog': pending.kind === 'legacy' }"
    v-bind="confirmation"
    :busy="Boolean(busy)"
    @confirm="applyConfirmation"
    @cancel="cancelConfirmation(true)"
  >
    <template v-if="pending?.kind === 'legacy'">
      <fieldset v-if="legacyConflict" class="legacy-choice" :disabled="Boolean(busy)">
        <legend>要使用的配置</legend>
        <label><input v-model="legacyChoice" type="radio" name="php-ini-origin" value="local" /> 保留安装目录配置</label>
        <label><input v-model="legacyChoice" type="radio" name="php-ini-origin" value="legacy" /> 用旧版 AppData 配置替换安装目录配置</label>
      </fieldset>
      <label v-if="external" class="legacy-risk">
        <input v-model="externalConfirmed" type="checkbox" :disabled="Boolean(busy)" />
        我确认处理外部 PHP 配置，迁移写入可能影响使用此 PHP 的其他程序。
      </label>
      <section v-if="legacyConflict" class="legacy-diff" aria-label="配置差异行" tabindex="0">
        <p class="config-meta">− 旧版 AppData · ＋ 安装目录</p>
        <ul v-if="legacyDifferences.rows.length">
          <li v-for="row in legacyDifferences.rows" :key="row.file + row.line" :class="row.file">
            <span>{{ row.file === 'legacy' ? '−' : '＋' }} {{ row.line }}</span><code>{{ row.text }}</code>
          </li>
        </ul>
        <p v-else class="config-meta">可见行内容一致，文件的换行格式有差异。</p>
        <p v-if="legacyDifferences.omitted" class="config-meta">已显示前 120 行差异。可按上方路径核对完整文件。</p>
      </section>
    </template>
  </PhpIniConfirmationDialog>
</template>

<style scoped>
.php-config {
  position: fixed;
  inset: 0 0 0 auto;
  width: clamp(420px, 52vw, 620px);
  height: 100dvh;
  max-width: 100%;
  max-height: 100dvh;
  margin: 0;
  padding: 0;
  overflow: hidden;
  border: 0;
  border-left: 1px solid var(--border-light);
  background: var(--surface);
  color: var(--text);
}
.php-config[open] { animation: slide-in 160ms ease-out; }
.php-config::backdrop { background: rgb(0 0 0 / 53%); }
@keyframes slide-in { from { transform: translateX(1.25rem); opacity: 0; } }
.config-layout { display: grid; grid-template-rows: auto minmax(0, 1fr) auto; height: 100%; }
.config-header, .config-body, .config-footer { padding: 1rem 1.25rem; }
.config-header { border-bottom: 1px solid var(--border); padding-bottom: 0; max-height: 34dvh; overflow: auto; }
.config-heading { display: flex; align-items: start; gap: 0.6rem; margin-bottom: 0.75rem; }
.config-heading > :first-child { flex: 1; }
.config-heading h2 { margin: 0 0 0.2rem; font-size: 1.12rem; line-height: 1.35; }
.config-heading .icon-button { flex-shrink: 0; font-size: 1.3rem; }
.config-meta, .config-message { color: var(--muted-strong); font-size: 0.75rem; }
.config-dirty, .config-note { color: var(--amber); font-size: 0.72rem; }
.config-location { display: flex; justify-content: space-between; align-items: center; gap: 0.55rem; margin-bottom: 0.5rem; }
.config-path { display: grid; gap: 0.2rem; min-width: 0; font-size: 0.78rem; }
.config-path code { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.config-location-actions { display: flex; gap: 0.65rem; flex-shrink: 0; }
.scope-hint { margin: 0.35rem 0; line-height: 1.5; }
.config-notice { display: flex; gap: 0.55rem; align-items: center; justify-content: space-between; padding: 0.4rem 0.55rem; margin: 0.5rem 0; border: 1px solid var(--border-light); border-radius: 0.4rem; font-size: 0.78rem; }
.config-notice button { flex-shrink: 0; }
.config-external { color: var(--amber); }
.config-empty { border: 1px solid var(--border-light); padding: 1rem; border-radius: 0.5rem; }
.config-empty h3 { margin: 0; font-size: 0.95rem; }
.config-empty p { margin: 0.4rem 0 0.6rem; }
.config-create-actions { display: flex; flex-wrap: wrap; gap: 0.45rem; }
.config-tabs { display: flex; gap: 0.55rem; }
.config-tabs button {
  min-height: 2.25rem;
  padding: 0.4rem 0.65rem;
  border: 0;
  border-bottom: 2px solid transparent;
  background: transparent;
  color: var(--muted-strong);
  font-size: 0.8rem;
}
.config-tabs button[aria-selected=true] { color: var(--cyan); border-bottom-color: var(--cyan); }
.config-body { overflow: auto; overscroll-behavior: contain; }
.extension-tools, .extension-filter { display: flex; align-items: center; gap: 0.45rem; }
.extension-tools { flex-wrap: wrap; gap: 0.65rem; margin-bottom: 0.75rem; }
.extension-filter { font-size: 0.75rem; }
.extension-tools input[type=search], textarea {
  min-width: 0;
  padding: 0.55rem 0.65rem;
  border: 1px solid var(--border-light);
  border-radius: 0.4rem;
  background: var(--surface-soft);
  color: var(--text);
  font-size: 0.8rem;
}
.extension-tools input[type=search] { flex: 1 1 8rem; }
:is(input, textarea):focus-visible { outline: 2px solid var(--cyan); outline-offset: 2px; }
input[type=checkbox] { flex: none; margin: 0; accent-color: var(--cyan); }
.extension-list { margin: 0; padding: 0; list-style: none; border: 1px solid var(--border); border-radius: 0.45rem; }
.extension-list li + li { border-top: 1px solid var(--border); }
.extension-option { display: flex; align-items: center; gap: 0.7rem; min-height: 36px; padding: 0.4rem 0.7rem; }
.extension-option:hover, .extension-option:focus-within { background: var(--surface-raised); }
.extension-label { display: flex; flex: 1; flex-wrap: wrap; align-items: center; gap: 0.2rem 0.45rem; overflow-wrap: anywhere; min-width: 0; font-size: 0.85rem; }
.extension-file { overflow-wrap: anywhere; max-width: 45%; text-align: right; }
.ini-panel { display: grid; grid-template-rows: minmax(220px, 1fr); height: 100%; }
.ini-panel textarea { width: 100%; resize: none; font: 0.78rem/1.55 var(--mono); }
.config-footer { display: grid; grid-template-rows: minmax(0, auto) auto; border-top: 1px solid var(--border); max-height: 20dvh; }
.config-messages { overflow: auto; }
.config-feedback { margin-bottom: 0.7rem; overflow-wrap: anywhere; font-size: 0.77rem; line-height: 1.5; }
.config-feedback code { display: block; margin-top: 0.2rem; }
.config-feedback[role=alert], .config-feedback.has-error { color: var(--red); }
.config-diagnostics { margin: 0.35rem 0 0; padding-left: 1.1rem; }
.config-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 0.45rem; }
.config-actions .close-button { margin-left: auto; }
.ini-legacy-dialog { width: min(42.5rem, calc(100% - 1.5rem)); }
.legacy-choice { display: grid; gap: 0.45rem; margin: 0 0 0.7rem; border: 1px solid var(--border-light); border-radius: 0.4rem; font-size: 0.8rem; }
.legacy-risk { display: flex; align-items: baseline; gap: 0.45rem; margin: 0 0 0.7rem; font-size: 0.8rem; line-height: 1.4; }
.legacy-diff { max-height: min(14rem, 30dvh); overflow: auto; margin: 0 0 0.7rem; border: 1px solid var(--border-light); border-radius: 0.4rem; }
.legacy-diff :is(p, li) { padding: 0.3rem 0.55rem; margin: 0; }
.legacy-diff ul { margin: 0; padding: 0; list-style: none; }
.legacy-diff li { display: grid; grid-template-columns: 4rem 1fr; gap: 0.35rem; font: 0.73rem/1.4 var(--mono); border-top: 1px solid var(--border); }
.legacy-diff li span { color: var(--cyan); }
.legacy-diff li.legacy span { color: var(--amber); }
.legacy-diff code { white-space: pre-wrap; overflow-wrap: anywhere; }
code { font-family: var(--mono); }
@media (max-width: 720px) {
  .php-config { width: 100%; border-left: 0; }
  .config-header, .config-body, .config-footer { padding-inline: 0.85rem; }
  .extension-file { display: none; }
}
@media (max-width: 420px) {
  .config-location { flex-wrap: wrap; }
}
@media (prefers-reduced-motion: reduce) {
  .php-config[open] { animation: none; }
}
</style>
