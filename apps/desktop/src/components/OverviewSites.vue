<script setup lang="ts">
import type { PhpServerState } from '../services/phpServer';
defineProps<{ sites: PhpServerState[]; error: string; loading: boolean }>();
const emit = defineEmits<{
  all: [];
  refresh: [];
  open: [serverId: string];
  logs: [serverId: string, event: MouseEvent];
  stop: [serverId: string, event: MouseEvent];
}>();
</script>

<template>
  <section id="overview-sites" class="panel overview-sites" aria-labelledby="overview-sites-title" tabindex="-1">
    <div class="panel-heading">
      <h2 id="overview-sites-title">运行中的网站</h2>
      <button type="button" class="text-button" @click="emit('all')">查看全部 <span aria-hidden="true">→</span></button>
    </div>
    <p v-if="error" class="inline-alert" role="alert">{{ error }}<button type="button" class="text-button" :disabled="loading" @click="emit('refresh')">重试</button></p>
    <p v-else-if="loading && !sites.length" class="panel-subtitle" role="status">正在读取网站状态…</p>
    <p v-else-if="!sites.length" class="panel-subtitle">暂无运行中的网站。</p>
    <ul v-if="sites.length" class="overview-site-list">
      <li v-for="site in sites.slice(0, 3)" :key="site.serverId" class="overview-site-row">
        <div class="overview-site-summary">
          <strong :title="site.name">{{ site.name }}</strong><span>PHP {{ site.version }}</span><code>{{ site.endpoint }}</code>
          <span v-if="site.diagnostic" class="overview-site-diagnostic">诊断模式 · 本次未加载 php.ini</span>
        </div>
        <div class="php-server-actions">
          <span v-if="site.phase === 'stopping'" class="panel-subtitle" role="status">停止中…</span>
          <button type="button" class="button ghost compact-button" :aria-label="`打开 ${site.name}`" :disabled="site.opening || site.phase === 'stopping'" @click="emit('open', site.serverId)">打开</button>
          <button type="button" class="button ghost compact-button" :aria-label="`${site.name}的日志`" aria-haspopup="dialog" @click="emit('logs', site.serverId, $event)">日志</button>
          <button type="button" class="button secondary compact-button" :aria-label="`停止 ${site.name}`" :disabled="site.phase === 'stopping'" @click="emit('stop', site.serverId, $event)">停止</button>
        </div>
        <p v-if="site.error" class="php-server-feedback" role="alert">{{ site.error }}</p>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.overview-site-summary .overview-site-diagnostic { color: var(--amber); }
</style>
