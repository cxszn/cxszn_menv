<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, onUpdated, ref } from 'vue';
import { version as appVersion } from '../../package.json';
import type { useClientUpdate } from './clientUpdate';
import StatusPill from './StatusPill.vue';

const props = defineProps<{ update: ReturnType<typeof useClientUpdate>; preview: boolean }>();
const emit = defineEmits<{ close: [] }>();
const { state, planId, percent, check, download, cancel, refreshSiteStatus, openPackage } = props.update;
const dialog = ref<HTMLDialogElement | null>(null);
const closeButton = ref<HTMLButtonElement | null>(null);
const installer = computed(() => state.info?.packageKind === 'installer');
const downloading = computed(() => state.task === 'download' && !state.file);
const siteMessage = computed(() => {
  if (state.siteStatus === 'checking') return '正在检查网站状态…';
  if (state.siteStatus === 'running') return '请先到网站管理手动停止运行中的网站，再重新检查网站。';
  return state.siteStatus === 'unknown' ? '目前无法确认网站状态，请重新检查网站。' : '';
});
const size = new Intl.NumberFormat('zh-CN', { maximumFractionDigits: 1, style: 'unit', unit: 'megabyte' });

onMounted(() => dialog.value?.showModal());
onBeforeUnmount(() => dialog.value?.close());
onUpdated(() => {
  if (dialog.value?.open && !dialog.value.contains(document.activeElement)) closeButton.value?.focus();
});
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm client-update-dialog" aria-labelledby="client-update-title"
    @cancel.prevent="emit('close')">
    <div class="client-update-header">
      <h2 id="client-update-title">检查 MEnv 更新</h2>
      <StatusPill v-if="preview" label="模拟预览" tone="warning" compact />
    </div>

    <div class="client-update-content" tabindex="0" role="region" aria-label="MEnv 更新详情">
      <p v-if="state.task === 'check'" role="status">正在从 GitHub 检查 MEnv 更新…</p>
      <template v-else>
        <div class="client-update-versions">
          <div><span>当前版本</span><strong>v{{ appVersion }}</strong><StatusPill label="preview" tone="warning" compact /></div>
          <span v-if="state.info && state.info.status !== 'current'" aria-hidden="true">→</span>
          <div v-if="state.info && state.info.status !== 'current'">
            <span>目标版本</span><strong>v{{ state.info.version }}</strong>
            <StatusPill v-if="state.info.prerelease" label="preview" tone="warning" compact />
          </div>
        </div>

        <p v-if="state.info?.status === 'current'" role="status">GitHub 暂无比当前版本更新的 MEnv。</p>
        <template v-else-if="state.info">
          <p v-if="!planId" role="status">暂无可核验更新包。{{ state.info.reason }}</p>
          <template v-else>
            <dl class="dialog-plan client-update-package">
              <div><dt>来源</dt><dd>GitHub · cxszn/cxszn_menv</dd></div>
              <div><dt>更新包</dt><dd>{{ installer ? '安装器 (.exe)' : '便携包 (.zip)' }}</dd></div>
              <div v-if="state.info.fileName"><dt>文件</dt><dd>{{ state.info.fileName }}</dd></div>
              <div v-if="state.info.sizeBytes"><dt>大小</dt><dd>{{ size.format(state.info.sizeBytes / 1_000_000) }}</dd></div>
              <div><dt>核验状态</dt><dd>{{ state.file ? '签名清单与文件摘要已核验' : '签名清单已核验' }}</dd></div>
            </dl>
            <p v-if="state.info.prerelease" class="client-update-preview">
              此预览版未进行 Windows 代码签名。<template v-if="installer">打开升级向导时，系统可能提示确认。</template>
            </p>
          </template>
        </template>

        <div v-if="downloading" class="client-update-progress">
          <p role="status">{{ state.cancelling ? '正在取消下载…' : percent === 100 ? '正在核验更新包…' : '正在下载更新包…' }}</p>
          <progress :value="percent" max="100" aria-label="MEnv 更新下载进度" />
          <p v-if="state.info?.sizeBytes">{{ percent }}% · {{ size.format(state.received / 1_000_000) }} / {{ size.format(state.info.sizeBytes / 1_000_000) }}</p>
        </div>
        <p v-if="state.cancelled" role="status">已取消下载。</p>
        <template v-if="state.file">
          <p role="status">{{ preview ? '模拟下载及核验完成。' : '下载及核验完成。' }}</p>
          <p>下载位置<br /><code>{{ state.file.path }}</code></p>
          <div v-if="installer && siteMessage" class="client-update-site-status">
            <span role="status" class="client-update-preview">{{ siteMessage }}</span>
            <button class="text-button" type="button" :disabled="state.siteStatus === 'checking' || Boolean(state.task)"
              @click="refreshSiteStatus">重新检查网站</button>
          </div>
        </template>
        <p v-if="state.error" class="inline-alert" role="alert">{{ state.error }}</p>
        <div v-if="state.info?.status !== 'current' && state.info?.notes" class="client-update-notes">
          <h3>更新内容</h3>
          <p>{{ state.info.notes }}</p>
        </div>
      </template>
      <p v-if="state.previousPath && !state.file" class="client-update-previous-path">上次下载位置<br /><code>{{ state.previousPath }}</code></p>
    </div>

    <p v-if="state.file && installer" class="dialog-copy client-update-exit-note">
      升级向导成功打开后，MEnv 将退出。请在向导中继续安装。
    </p>
    <div class="dialog-actions client-update-actions">
      <button ref="closeButton" class="button secondary" type="button" autofocus @click="emit('close')">
        {{ downloading ? '收起' : '关闭' }}
      </button>
      <button v-if="downloading" class="button secondary" type="button" :disabled="state.cancelling" @click="cancel">取消下载</button>
      <template v-else-if="state.file">
        <button class="button secondary" type="button" :disabled="state.siteStatus === 'checking' || Boolean(state.task)" @click="check">再次检查</button>
        <button :class="['button', installer ? 'secondary' : 'primary']" type="button" :disabled="Boolean(state.task)" @click="openPackage('folder')">
          打开所在文件夹
        </button>
        <button v-if="installer" class="button primary" type="button" :disabled="state.siteStatus !== 'clear' || Boolean(state.task)"
          @click="openPackage('install')">{{ state.task === 'install' ? '正在打开…' : '退出并打开升级向导' }}</button>
      </template>
      <template v-else-if="state.task !== 'check'">
        <button v-if="!planId || state.attempted" :class="['button', planId ? 'secondary' : 'primary']" type="button" @click="check">
          {{ !state.info && state.error ? '重试' : '再次检查' }}
        </button>
        <button v-if="planId" class="button primary" type="button" @click="download">
          {{ state.attempted ? '重试下载' : '确认下载' }}
        </button>
      </template>
    </div>
  </dialog>
</template>

<style scoped>
.client-update-dialog {
  width: min(520px, calc(100vw - 2rem));
  max-height: calc(100dvh - 2rem);
  overflow: hidden;
}
.client-update-dialog[open] { display: flex; flex-direction: column; }
.client-update-header { display: flex; align-items: center; flex-wrap: wrap; gap: 0.6rem; margin-bottom: 0.8rem; }
.client-update-header h2 { margin: 0; }
.client-update-content { overflow: auto; min-height: 0; margin: 0 -0.4rem; padding: 0 0.4rem; color: var(--muted-strong); font-size: 0.78rem; line-height: 1.65; overflow-wrap: anywhere; }
.client-update-content:focus-visible { outline: 1px solid var(--cyan); outline-offset: -1px; }
.client-update-versions { display: flex; flex-wrap: wrap; align-items: center; gap: 0.6rem 1rem; margin-bottom: 0.85rem; }
.client-update-versions > div { display: flex; flex-wrap: wrap; align-items: center; gap: 0.45rem; }
.client-update-versions strong { color: var(--text); font-family: var(--mono); }
.client-update-package { margin: 0 0 0.8rem; }
.client-update-package dt { flex-shrink: 0; }
.client-update-package dd { color: var(--text); margin: 0; text-align: right; }
.client-update-preview { color: var(--amber); }
.client-update-notes { margin-bottom: 0.9rem; }
.client-update-notes h3 { color: var(--text); font-size: 0.8rem; margin: 0 0 0.35rem; }
.client-update-notes p { margin: 0; white-space: pre-wrap; }
.client-update-progress { display: grid; gap: 0.3rem; padding-bottom: 0.65rem; }
.client-update-progress p { margin: 0; }
.client-update-progress progress { width: 100%; accent-color: var(--cyan); }
.client-update-site-status { display: flex; flex-wrap: wrap; align-items: center; gap: 0 0.6rem; margin-bottom: 0.7rem; }
.client-update-previous-path { margin: 0.4rem 0 0.7rem; }
.client-update-exit-note { margin: 0; padding-top: 0.7rem; }
.client-update-actions { flex-wrap: wrap; padding-top: 0.65rem; }
@media (max-width: 420px) {
  .client-update-dialog { padding: 1rem; }
}
</style>
