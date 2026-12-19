<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import type { PhpServerState } from '../services/phpServer';
import type { PhpSiteWriteAction } from '../services/siteManagement';
import { editablePhpProjectIni, phpSiteProjectSettings, type PhpVersionIni } from '../services/siteProject';
import type { PhpSite, RuntimeRecord } from '../types/runtime';

const props = defineProps<{
  site: PhpSite;
  runtime?: RuntimeRecord | undefined;
  versionIni?: PhpVersionIni | null;
  serverId: string | null;
  running?: PhpServerState | undefined;
  action: PhpSiteWriteAction | 'start-only' | 'restart-only' | 'diagnose';
  restartNeeded: boolean;
  busy: boolean;
  error: string;
}>();
const emit = defineEmits<{ cancel: []; confirm: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);
onMounted(() => dialog.value?.showModal());
onBeforeUnmount(() => dialog.value?.close());

const actionLabel = computed(() => ({
  save: '保存配置', start: '保存并启动', restart: '保存并重启', remove: '移除配置',
  'start-only': '启动网站', 'restart-only': '重启网站',
  diagnose: props.serverId ? '停止并以诊断模式启动' : '以诊断模式启动',
})[props.action]);
const diagnostic = computed(() => props.action === 'diagnose');
const settings = computed(() => phpSiteProjectSettings(props.site, props.runtime, props.versionIni));
const launches = computed(() => props.action !== 'save' && props.action !== 'remove');
const stops = computed(() => props.serverId && ['remove', 'restart', 'restart-only', 'diagnose'].includes(props.action));
const loadsCustomIni = computed(() => settings.value.iniMode === 'custom' && !diagnostic.value);
const scope = computed(() => {
  if (diagnostic.value) return props.serverId
    ? '先停止此网站的当前进程，再按已保存的设置启动。本次忽略 php.ini，不会修改网站配置。'
    : '按已保存的设置启动。本次忽略 php.ini，不会修改网站配置。';
  if (props.action === 'remove') return props.serverId
    ? '先停止此网站，再移除配置。网站目录和文件会保留。' : '移除此网站的配置。网站目录和文件会保留。';
  if (props.action === 'restart') return '先保存配置，再停止此网站的当前进程并用新配置启动。';
  if (props.action === 'restart-only') return '停止此网站的当前进程，再按已保存的配置启动。';
  if (props.action === 'start') return '先保存配置，再启动此网站。启动失败时可保留配置并重试。';
  if (props.action === 'start-only') return '按已保存的配置启动此网站，仅监听本机地址。';
  return props.restartNeeded ? '仅保存网站配置。当前进程继续运行，新设置将在重启后生效。'
    : '仅保存网站配置。';
});
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm site-confirm" aria-labelledby="site-confirm-title"
    aria-describedby="site-confirm-scope" @cancel.prevent="!busy && emit('cancel')">
    <h2 id="site-confirm-title">{{ diagnostic && serverId ? '停止当前实例并以诊断模式重启' : actionLabel }}「{{ site.name }}」？</h2>
    <div class="site-confirm-content">
      <p id="site-confirm-scope" class="dialog-copy">{{ scope }}</p>
      <div class="dialog-plan">
        <div><span>项目根目录</span><strong class="confirm-path">{{ settings.projectRoot }}</strong></div>
        <div><span>实际运行目录</span><strong class="confirm-path">{{ site.docroot }}</strong></div>
        <div><span>PHP {{ site.version }}</span><strong class="confirm-path">{{ site.executablePath }}</strong></div>
        <div><span>运行模式</span><strong>{{ settings.serverLabel }}</strong></div>
        <div>
          <span>配置来源</span>
          <strong class="confirm-path">
            {{ settings.iniLabel }}
            <template v-if="diagnostic">· 本次未加载</template>
            <template v-else-if="settings.legacyIni">· 旧版配置，待迁移</template>
            <template v-if="settings.iniPath"> · {{ settings.iniPath }}</template>
          </strong>
        </div>
        <div><span>本机地址</span><strong>http://127.0.0.1:{{ site.port }}</strong></div>
        <div v-if="stops">
          <span>将停止的进程</span>
          <strong>
            <template v-if="running?.pid">PID {{ running.pid }} · </template>
            {{ running ? `http://127.0.0.1:${running.port}` : serverId }}
          </strong>
        </div>
      </div>
      <p v-if="action === 'remove' && settings.iniMode === 'custom' && settings.iniPath" class="dialog-copy">独立 php.ini 会保留。</p>
      <p v-if="launches && !diagnostic && settings.thirdPartyIni" class="dialog-copy config-note">第三方安装配置可由外部修改。</p>
      <p v-if="launches && (settings.laravel || loadsCustomIni)" class="dialog-copy">
        <template v-if="settings.laravel">Laravel 模式会执行项目内的框架路由脚本。</template>
        <template v-if="loadsCustomIni">
          <span v-if="!editablePhpProjectIni(site)" class="config-note">外部自选配置 · 只读。</span>
          独立 php.ini 可加载其中配置的 PHP 扩展。
        </template>
        {{ loadsCustomIni ? '请确认项目和配置文件来源可信。' : '请确认项目来源可信。' }}
      </p>
      <p v-if="error" class="inline-alert" role="alert">{{ error }}</p>
    </div>
    <div class="dialog-actions web-dialog-actions">
      <button type="button" class="button secondary" autofocus :disabled="busy" @click="emit('cancel')">取消</button>
      <button type="button" class="button" :class="action === 'remove' ? 'danger' : 'primary'" :disabled="busy" @click="emit('confirm')">
        {{ busy ? '正在应用…' : diagnostic ? actionLabel : `确认${actionLabel}` }}
      </button>
    </div>
  </dialog>
</template>

<style scoped>
h2 { overflow-wrap: anywhere; }
.site-confirm { max-height: calc(100dvh - 3rem); }
.site-confirm[open] { display: flex; flex-direction: column; overflow: hidden; }
.site-confirm-content { min-height: 0; overflow: auto; }
.web-dialog-actions { flex-shrink: 0; }
.config-note { color: var(--amber); }
</style>
