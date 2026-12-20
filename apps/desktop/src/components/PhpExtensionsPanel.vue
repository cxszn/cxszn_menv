<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { PhpIniExtension } from '../services/phpIni';
import type { RuntimeRecord } from '../types/runtime';
import type { PhpExtensionManager, PhpExtensionRow } from './phpExtensionState';

const props = defineProps<{
  rows: PhpExtensionRow[];
  manager: PhpExtensionManager;
  runtime: RuntimeRecord;
  canEdit: boolean;
  blocked: boolean;
  dirty: boolean;
  initialExtension?: string | undefined;
}>();
const emit = defineEmits<{ toggle: [extension: PhpIniExtension, enabled: boolean, event?: Event] }>();
const search = ref(props.initialExtension?.replace(/^ext-/i, '') ?? '');
const origin = ref('all');
const state = ref('all');
const searchField = ref<HTMLInputElement | null>(null);
const list = ref<HTMLUListElement | null>(null);
const cancelPlan = ref<HTMLButtonElement | null>(null);
watch(() => props.manager.pending, (pending) => {
  if (pending) cancelPlan.value?.focus();
  else searchField.value?.focus();
}, { flush: 'post' });
const origins = { all: '全部', 'built-in': '内置', bundled: '随包', 'third-party': '第三方', local: '本地 DLL' };
const declarations = { enabled: '已声明启用', disabled: '未声明', enable: '待启用', disable: '待停用' };
const states = { loaded: '● 已加载', 'not-enabled': '○ 未启用', 'load-failed': '▲ 加载失败', 'not-installed': '○ 未安装', unchecked: '◌ 尚未检查' };
const actions = { install: '安装', upgrade: '升级', uninstall: '卸载' };
const locked = computed(() => props.blocked || Boolean(props.manager.busy || props.manager.pending));
const canManage = computed(() => props.runtime.source !== 'detected-unmanaged');
const plan = computed(() => props.manager.pending?.kind === 'plan' ? props.manager.pending.plan.phpExtension : null);
const externalImagick = computed(() => {
  const pending = props.manager.pending;
  return pending?.kind === 'external' && props.manager.report?.options.some((option) => option.name === 'imagick'
    && (option.artifactId === pending.artifactId || option.installedArtifactId === pending.artifactId));
});
const filtered = computed(() => {
  const query = search.value.trim().toLowerCase();
  return props.rows.filter((row) => (!query || [row.name, row.fileName, row.name === 'imagick' ? 'image' : ''].some((value) => value?.toLowerCase().includes(query)))
    && (origin.value === 'all' || row.origin === origin.value)
    && (state.value === 'all' || (state.value === 'enabled' ? row.origin === 'built-in' || row.active > 0
      : state.value === 'disabled' ? row.origin !== 'built-in' && !row.active : row.state === state.value)));
});
const installed = computed(() => props.rows.find(({ name }) => name === props.manager.installedName));

function toggle(row: PhpExtensionRow, event?: Event) {
  if (props.canEdit && !locked.value && row.origin !== 'built-in' && (row.fileName || row.active)) emit('toggle', row, !row.active, event);
}
function reset() {
  search.value = '';
  origin.value = 'all';
  state.value = 'all';
}
function focusSearch(name?: string) {
  if (name) { reset(); search.value = name; }
  searchField.value?.focus();
  searchField.value?.select();
}
function rowKey(event: KeyboardEvent, row: PhpExtensionRow, index: number) {
  if (event.target !== event.currentTarget) return;
  if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault();
    const rows = list.value?.querySelectorAll<HTMLElement>('.extension-row');
    rows?.[(index + (event.key === 'ArrowDown' ? 1 : -1) + rows.length) % rows.length]?.focus();
  } else if (event.key === ' ') {
    event.preventDefault();
    toggle(row);
  } else if (event.key === 'Enter') {
    event.preventDefault();
    const element = event.currentTarget as HTMLElement;
    const primary = element.querySelector<HTMLButtonElement>('.row-actions button:not(:disabled)');
    const details = element.querySelector<HTMLDetailsElement>('details');
    if (primary) primary.click();
    else if (details) details.open = !details.open;
  }
}
const bytes = (size: number) => size >= 1048576 ? (size / 1048576).toFixed(2) + ' MiB'
  : size >= 1024 ? (size / 1024).toFixed(1) + ' KiB' : size + ' B';
defineExpose({ focusSearch });
</script>

<template>
  <div class="extensions-panel">
    <div class="extension-tools">
      <div class="extension-search">
        <input ref="searchField" v-model="search" type="search" aria-label="搜索扩展名" placeholder="搜索扩展名或 DLL" />
        <button v-if="search" type="button" class="text-button" aria-label="清空扩展搜索" @click="search = ''">清空</button>
      </div>
      <div class="extension-filters">
        <div role="radiogroup" aria-label="扩展来源" class="origin-filters">
          <label v-for="(label, value) in origins" :key="value" :class="{ selected: origin === value }">
            <input v-model="origin" type="radio" name="php-extension-origin" :value="value" />{{ label }}
          </label>
        </div>
        <select v-model="state" aria-label="扩展状态筛选">
          <option value="all">全部状态</option>
          <option value="enabled">已启用声明</option>
          <option value="disabled">未启用声明</option>
          <option value="loaded">已加载</option>
          <option value="not-installed">未安装</option>
          <option value="load-failed">加载失败</option>
          <option value="unchecked">尚未检查</option>
        </select>
      </div>
      <div class="probe-actions">
        <span class="subtle" aria-live="polite">{{ filtered.length }} / {{ rows.length }} 项</span>
        <button type="button" class="text-button" :disabled="locked" @click="manager.load()">刷新列表</button>
        <button type="button" class="text-button" :disabled="locked" @click="manager.load(true)">{{ manager.busy === 'check' ? '正在检查…' : '检查实际加载' }}</button>
      </div>
      <p class="subtle probe-hint">检查会加载已保存配置及其中扩展，请先核对来源。<span v-if="dirty">未保存草稿不参与检查。</span></p>
      <p v-if="manager.report?.iniPath" class="subtle probe-hint">检查配置：<code>{{ manager.report.iniPath }}</code></p>
      <p v-if="!canManage" class="notice">仅扫描发现的 PHP 需先登记，才能安装、升级或卸载 DLL。</p>
    </div>

    <div v-if="manager.error && !manager.pending" class="extension-error" role="alert">{{ manager.error }}</div>
    <p v-if="manager.report?.hadStartupDiagnostics" class="extension-warnings" role="status">PHP 启动时有诊断信息，请核对扩展声明、依赖及构建。</p>
    <div v-if="manager.status" class="extension-result" role="status">
      {{ manager.status }}
      <button v-if="installed && !installed.active" type="button" class="text-button" :disabled="locked" @click="focusSearch(installed.name); toggle(installed)">启用 {{ installed.name }}</button>
      <span v-if="installed && !canEdit" class="subtle">请先按配置页提示启用本次编辑。</span>
      <span v-if="installed?.declaration === 'enable'" class="subtle">已加入启用草稿。请点击底部“保存配置…”并单独确认保存，覆盖前会备份。</span>
    </div>
    <div v-if="manager.busy === 'read'" class="subtle" role="status">正在读取扩展…</div>
    <div v-if="manager.report?.warnings.length" class="extension-warnings" role="status">
      <p v-for="warning in manager.report.warnings" :key="warning">{{ warning }}</p>
    </div>

    <ul v-if="filtered.length" ref="list" class="extension-list" aria-label="PHP 扩展">
      <li v-for="(row, index) in filtered" :key="row.name" class="extension-row" tabindex="0" @keydown="rowKey($event, row, index)">
        <div class="extension-summary">
          <label class="extension-toggle">
            <input type="checkbox" :aria-label="row.name + ' 启用声明'" :checked="row.origin === 'built-in' || Boolean(row.active)"
              :disabled="!canEdit || locked || row.origin === 'built-in' || (!row.fileName && !row.active)"
              @change="toggle(row, $event)" />
            <code>{{ row.name }}</code>
          </label>
          <span class="origin">{{ origins[row.origin] }}<template v-if="row.canUninstall"> · MEnv 已装</template><template v-else-if="row.option?.artifactId && !row.fileName"> · 签名候选</template></span>
          <span class="load-state" :class="row.state">{{ states[row.state] }}</span>
        </div>
        <div class="extension-detail">
          <span v-if="row.origin === 'built-in'" class="subtle">内置扩展不可停用</span>
          <span v-else :class="['declaration', { draft: row.declaration === 'enable' || row.declaration === 'disable' }]">{{ declarations[row.declaration] }}<template v-if="row.declaration === 'enable' || row.declaration === 'disable'"> · 待保存</template></span>
          <span v-if="row.version" class="subtle">v{{ row.version }}</span>
          <code v-if="row.fileName" class="subtle">{{ row.fileName }}</code>
          <span v-if="row.active > 1" class="warning">重复声明</span>
          <span v-if="row.customPath" class="warning">自定义路径</span>
        </div>
        <p v-if="row.name === 'imagick'" class="subtle row-note">用于图片读取、转换与缩放。<template v-if="row.dllPath">受管 DLL：<code>{{ row.dllPath }}</code>。核心运行库位于 php.exe 同目录，格式模块及其他配套文件位于 ext\menv-imagick。若已有 PHP 版本命令，请先在环境管理更新命令后再用。<template v-if="/[^\x00-\x7f]/.test(row.dllPath)">中文等非 ASCII 路径使用 MENV_IMAGICK_DIR 展开，需通过新版 MEnv 命令或 MEnv 网站启动入口运行。</template></template></p>
        <p v-if="row.origin === 'local'" class="subtle row-note">来源未核实，MEnv 不覆盖或删除此 DLL。</p>
        <p v-if="row.option?.reason" class="subtle row-note">{{ row.option.reason }}</p>
        <details v-if="row.state === 'load-failed'" class="failure-detail">
          <summary>查看未加载原因</summary>
          <p>{{ row.fileName ? '配置已声明启用，请检查扩展依赖和 PHP 构建。' : '未在默认扩展目录发现对应 DLL，请检查扩展安装状态和配置路径。' }}</p>
          <p v-if="!manager.report?.hadStartupDiagnostics">PHP 未返回具体启动诊断。</p>
          <p v-for="warning in manager.report?.warnings" :key="warning">{{ warning }}</p>
        </details>
        <div v-if="row.canInstall || row.canUpgrade || row.canUninstall" class="row-actions">
          <button v-if="row.canInstall" type="button" class="text-button" :disabled="locked || !canManage" @click="manager.request('install', row.option!.artifactId!)">安装…</button>
          <button v-if="row.canUpgrade" type="button" class="text-button" :disabled="locked || !canManage" @click="manager.request('upgrade', row.option!.artifactId!)">升级 {{ row.option?.available }}…</button>
          <button v-if="row.canUninstall" type="button" class="text-button" :disabled="locked || !canManage" @click="manager.request('uninstall', row.option!.installedArtifactId!)">卸载…</button>
        </div>
      </li>
    </ul>
    <div v-else class="empty-extensions">
      <p class="subtle">{{ rows.length ? '没有符合条件的扩展。' : '尚未发现扩展。' }}</p>
      <button v-if="rows.length" type="button" class="text-button" @click="reset">重置筛选</button>
    </div>

    <section v-if="manager.pending" class="extension-confirm" aria-label="扩展操作确认" aria-live="polite">
      <template v-if="manager.pending.kind === 'external'">
        <h3>允许本次{{ actions[manager.pending.action] }}外部目录中的扩展？</h3>
        <p>这是手动登记的 PHP。此操作会写入该 PHP 目录，仅处理 MEnv 归属的签名扩展，不接管外部 DLL。</p>
        <p v-if="externalImagick">本次 Imagick 操作涉及 php.exe 同目录的 CORE_RL_*.dll，以及 ext\menv-imagick 中的扩展、格式模块及许可证。任何同名文件冲突均中止，外部原件不接管；用户级 PATH 保持不变。请在下一步核对实际目录和文件数量。</p>
        <code>{{ runtime.path }}</code>
        <p>允许后生成具体计划，核对目标、版本与来源后还需再次确认。不会自动修改 php.ini。</p>
      </template>
      <template v-else-if="plan">
        <h3>{{ actions[plan.action] }} {{ plan.name }}？</h3>
        <dl>
          <dt>版本</dt><dd>{{ plan.previousVersion && plan.previousVersion !== plan.version ? plan.previousVersion + ' → ' : '' }}{{ plan.version }}</dd>
          <dt>目标 DLL</dt><dd><code>{{ plan.dllPath }}</code></dd>
          <template v-if="plan.name === 'imagick'">
            <dt>作用</dt><dd>图片读取、转换与缩放。</dd>
            <dt>核心运行库目录</dt><dd><code>{{ plan.dllPath.replace(/[\\/]ext[\\/]menv-imagick[\\/][^\\/]+$/i, '') }}</code><template v-if="plan.rootFileCount != null"> · {{ plan.rootFileCount }} 个核心 DLL（CORE_RL_*.dll）</template>，与 php.exe 同目录。</dd>
            <dt>私有目录</dt><dd><code>{{ plan.dllPath.replace(/[\\/][^\\/]+$/, '') }}</code><template v-if="plan.runtimeFileCount != null && plan.rootFileCount != null"> · {{ plan.runtimeFileCount - plan.rootFileCount + 1 }} 个文件（含主 DLL、格式模块及许可证）</template>。</dd>
            <template v-if="plan.runtimeFileCount != null"><dt>配套文件</dt><dd>{{ plan.runtimeFileCount }} 个配套文件（不含主 DLL）。</dd></template>
          </template>
          <dt>PHP 构建</dt><dd>{{ plan.phpBuild }}</dd>
          <dt>来源</dt><dd>PHP 官方 · downloads.php.net · {{ plan.artifactId }}</dd>
          <dt>下载包大小</dt><dd>{{ plan.action === 'uninstall' ? '不下载文件' : bytes(plan.size) }}</dd>
          <dt>影响范围</dt><dd>当前 PHP 安装{{ plan.manual ? '（外部目录）' : '' }}。不会自动修改 php.ini，也不会停止已有进程。</dd>
        </dl>
        <p v-if="plan.name === 'imagick'">仅处理已核实归属的根目录和私有目录文件，外部原件不接管；任何同名文件冲突均中止。{{ plan.action === 'uninstall' ? '卸载仅删除归属和内容均核验通过的文件。' : '文件按上述目录安装。' }}用户级 PATH 保持不变。<template v-if="/[^\x00-\x7f]/.test(plan.dllPath)">中文等非 ASCII 路径启用使用 MENV_IMAGICK_DIR 展开为实际私有目录，需通过新版 MEnv 命令或 MEnv 网站启动入口运行。</template><template v-else>启用使用私有 DLL 的绝对路径。</template>不会修改 extension_dir。若已有 PHP 版本命令，请先在环境管理更新命令后再用。保存配置后，请重启相关网站并重新运行 PHP 命令。</p>
        <details><summary>扩展完整性信息</summary><code>DLL SHA-256 {{ plan.sha256 }}</code></details>
        <p v-if="plan.action === 'uninstall'" class="warning">卸载会删除该扩展及其安装记录。请先在引用它的配置中停用并保存。</p>
      </template>
      <p v-if="manager.error" class="extension-error" role="alert">{{ manager.error }}</p>
      <p v-if="manager.busy" role="status">{{ manager.busy === 'apply' ? '正在执行，请等待结果…' : '正在生成计划…' }}</p>
      <div class="confirm-actions">
        <button ref="cancelPlan" type="button" class="button secondary" :disabled="Boolean(manager.busy)" @click="manager.cancel()">取消</button>
        <button type="button" class="button primary" :disabled="Boolean(manager.busy)" @click="manager.confirm()">{{ manager.pending.kind === 'external' ? '允许本次生成计划' : plan?.action === 'uninstall' ? '确认卸载' : plan?.action === 'upgrade' ? '确认下载并升级' : '确认下载并安装' }}</button>
      </div>
    </section>
  </div>
</template>

<style scoped>
.extensions-panel { position: relative; min-width: 0; font-size: 0.78rem; }
.extension-tools { display: grid; gap: 0.45rem; margin-bottom: 0.65rem; }
.extension-search, .probe-actions, .extension-summary, .extension-toggle, .extension-detail, .row-actions, .confirm-actions { display: flex; align-items: center; gap: 0.45rem; }
.extension-search input { flex: 1; min-width: 0; }
input[type=search], select { min-height: 32px; padding: 0.3rem 0.5rem; border: 1px solid var(--border-light); border-radius: 0.35rem; background: var(--surface-soft); color: var(--text); font: inherit; }
.extension-filters { display: flex; flex-wrap: wrap; gap: 0.4rem; justify-content: space-between; }
.origin-filters { display: flex; flex-wrap: wrap; gap: 0.2rem; align-items: center; }
.origin-filters label { position: relative; border: 1px solid transparent; border-radius: 0.3rem; padding: 0.25rem 0.35rem; cursor: pointer; }
.origin-filters label.selected { color: var(--cyan); background: var(--surface-raised); border-color: var(--border-light); }
.origin-filters input { position: absolute; width: 1px; height: 1px; opacity: 0; }
.origin-filters label:focus-within { outline: 2px solid var(--cyan); outline-offset: 1px; }
.probe-actions > :first-child { margin-right: auto; }
.subtle { color: var(--muted-strong); font-size: 0.73rem; }
.probe-hint, .notice { margin: 0; line-height: 1.45; overflow-wrap: anywhere; }
.notice, .warning, .draft { color: var(--amber); }
.extension-list { margin: 0; padding: 0; border: 1px solid var(--border); border-radius: 0.4rem; list-style: none; }
.extension-row { padding: 0.5rem 0.6rem; min-height: 58px; }
.extension-row + .extension-row { border-top: 1px solid var(--border); }
.extension-row:hover, .extension-row:focus-within { background: var(--surface-raised); }
.extension-summary { flex-wrap: wrap; }
.extension-toggle { min-width: 0; overflow-wrap: anywhere; font-size: 0.82rem; }
.extension-toggle input { margin: 0; accent-color: var(--cyan); }
.origin { color: var(--muted-strong); font-size: 0.7rem; }
.load-state { margin-left: auto; font-size: 0.73rem; white-space: nowrap; }
.loaded { color: var(--cyan); }
.load-failed, .extension-error { color: var(--red); }
.not-enabled, .not-installed, .unchecked { color: var(--muted-strong); }
.extension-detail { flex-wrap: wrap; margin: 0.25rem 0 0 1.3rem; font-size: 0.72rem; }
.extension-detail code, code { overflow-wrap: anywhere; font-family: var(--mono); }
.row-note { margin: 0.25rem 0 0 1.3rem; }
.row-actions { justify-content: end; margin-top: 0.15rem; }
.failure-detail { margin: 0.35rem 0 0 1.3rem; color: var(--red); overflow-wrap: anywhere; }
.failure-detail p { margin: 0.35rem 0; line-height: 1.5; }
.extension-error, .extension-result, .extension-warnings { margin: 0 0 0.6rem; line-height: 1.5; overflow-wrap: anywhere; }
.extension-warnings { color: var(--amber); }
.extension-warnings p { margin: 0.2rem 0; }
.extension-confirm { position: sticky; bottom: -1rem; margin: 0.65rem -0.25rem 0; padding: 0.65rem; max-height: 44dvh; overflow: auto; border: 1px solid var(--cyan); border-radius: 0.4rem; background: var(--surface); box-shadow: 0 -3px 12px rgb(0 0 0 / 10%); }
.extension-confirm h3 { margin: 0 0 0.45rem; font-size: 0.85rem; }
.extension-confirm p { margin: 0.4rem 0; line-height: 1.5; }
.extension-confirm dl { display: grid; grid-template-columns: auto minmax(0, 1fr); gap: 0.35rem 0.6rem; margin: 0.5rem 0; }
.extension-confirm dt { color: var(--muted-strong); }
.extension-confirm dd { margin: 0; overflow-wrap: anywhere; }
.confirm-actions { justify-content: end; margin-top: 0.65rem; flex-wrap: wrap; }
:is(button, input, select, summary, .extension-row):focus-visible { outline: 2px solid var(--cyan); outline-offset: 2px; }
</style>
