<script setup lang="ts">
import { computed } from 'vue';
import type { PhpServerState } from '../services/phpServer';
import StatusPill from './StatusPill.vue';

const props = defineProps<{
  sites: PhpServerState[];
  statusError: string;
  preview: boolean;
  expanded: boolean;
  refreshing: boolean;
  focusedIds: Set<string>;
  runtimesLoaded: boolean;
  canRetry: (site: PhpServerState) => boolean;
}>();
const emit = defineEmits<{
  toggle: [];
  open: [serverId: string];
  logs: [serverId: string, event: MouseEvent];
  stop: [serverId: string, event: MouseEvent];
  retry: [site: PhpServerState, event: MouseEvent];
  clear: [serverId: string, event: MouseEvent];
  refresh: [];
}>();

const running = computed(() => props.sites.filter(({ phase }) => phase === 'running').length);
const stopping = computed(() => props.sites.filter(({ phase }) => phase === 'stopping').length);
const abnormal = computed(() => props.sites.length - running.value - stopping.value);
const labels = { running: '运行中', stopping: '停止中…', exited: '已退出', failed: '启动失败' };
</script>

<template>
  <section class="php-server-status" aria-label="本地网站">
    <button v-if="sites.length > 1" type="button" class="php-sites-summary" :aria-expanded="expanded"
      aria-controls="php-sites-list" @click="emit('toggle')">
      <strong>本地网站</strong>
      <span>{{ statusError ? '状态未知' : `运行中 ${running}` }}</span>
      <span v-if="stopping">停止中 {{ stopping }}</span>
      <span v-if="abnormal">异常 {{ abnormal }}</span>
      <span class="php-sites-toggle">{{ expanded ? '收起' : '展开' }} <span aria-hidden="true">{{ expanded ? '▴' : '▾' }}</span></span>
    </button>
    <ul id="php-sites-list" :class="{ 'php-sites-scroll': sites.length > 1 }" aria-label="本地网站列表"
      v-show="sites.length === 1 || expanded">
      <li v-for="site in sites" :id="`php-site-${site.serverId}`" :key="site.serverId" tabindex="-1" class="php-site-row"
        :class="{ 'php-site-focused': focusedIds.has(site.serverId) }" :aria-label="`${site.name}，PHP ${site.version}，${site.endpoint}`">
        <div class="php-server-summary">
          <StatusPill :label="statusError && site.phase === 'running' ? '状态未知' : labels[site.phase]"
            :tone="statusError && site.phase === 'running' ? 'warning' : site.phase === 'running' ? 'success' : site.phase === 'stopping' ? 'warning' : 'error'" compact />
          <strong class="php-site-name" :title="site.name">{{ site.name }}</strong>
          <span>PHP {{ site.version }}</span>
          <code>{{ site.endpoint }}</code>
          <span v-if="runtimesLoaded && !canRetry(site)">PHP 来源已变更</span>
          <span v-if="preview">{{ site.opened ? '已模拟打开地址' : '模拟预览' }}</span>
        </div>
        <div class="php-server-actions">
          <button v-if="site.phase === 'running' || site.phase === 'stopping'" type="button" class="button ghost compact-button"
            :aria-label="`打开 ${site.name}（端口 ${site.port}）`" :disabled="site.opening || site.phase === 'stopping'" @click="emit('open', site.serverId)">打开</button>
          <button type="button" class="button ghost compact-button" aria-haspopup="dialog"
            :aria-label="`${site.name}（端口 ${site.port}）的日志`" @click="emit('logs', site.serverId, $event)">日志</button>
          <button v-if="site.phase === 'running' || site.phase === 'stopping'" type="button" class="button secondary compact-button"
            :aria-label="`停止 ${site.name}（端口 ${site.port}）`" :disabled="site.phase === 'stopping'" @click="emit('stop', site.serverId, $event)">停止</button>
          <template v-else>
            <button v-if="canRetry(site)" type="button" class="button secondary compact-button" aria-haspopup="dialog"
              :aria-label="`重试 ${site.name}（端口 ${site.port}）`" @click="emit('retry', site, $event)">重试</button>
            <button type="button" class="button ghost compact-button" :aria-label="`清除 ${site.name}（端口 ${site.port}）的记录`"
              @click="emit('clear', site.serverId, $event)">清除记录</button>
          </template>
        </div>
        <code tabindex="0" class="php-site-path" :title="site.docroot" :aria-label="`网站根目录 ${site.docroot}`">{{ site.docroot }}</code>
        <p v-if="site.error" class="php-server-feedback" role="alert">{{ site.error }}</p>
      </li>
    </ul>
    <p v-if="statusError" class="php-server-feedback" role="alert">{{ statusError }}
      <button type="button" class="text-button" :disabled="refreshing" @click="emit('refresh')">
        {{ refreshing ? '正在查询…' : '重新查询' }}
      </button>
    </p>
  </section>
</template>
