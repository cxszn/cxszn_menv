<script setup lang="ts">
import { version as appVersion } from '../../package.json';

defineProps<{ activeView: string; runningSiteCount?: number; statusUnknown?: boolean; updateLabel?: string }>();
const emit = defineEmits<{ select: [view: string]; update: [event: MouseEvent] }>();

const navItems = [
  { id: 'overview', label: '总览', icon: '⌂' },
  { id: 'runtimes', label: '环境管理', icon: '◈' },
  { id: 'sites', label: '网站管理', icon: '◎' },
  { id: 'activity', label: '活动日志', icon: '◷' },
];
</script>

<template>
  <aside class="sidebar" aria-label="主导航">
    <div class="brand-block">
      <div class="brand-mark" aria-hidden="true">M</div>
      <div>
        <p class="brand-name">MEnv</p>
        <p class="brand-caption">Developer runtimes</p>
      </div>
    </div>

    <nav class="nav-list" aria-label="工作区">
      <button
        v-for="item in navItems"
        :key="item.id"
        type="button"
        class="nav-item"
        :class="{ active: activeView === item.id }"
        :aria-label="item.label"
        :title="item.label"
        :aria-current="activeView === item.id ? 'page' : undefined"
        @click="emit('select', item.id)"
      >
        <span class="nav-icon" aria-hidden="true">{{ item.icon }}</span>
        <span class="nav-label">{{ item.label }}</span>
        <span v-if="item.id === 'sites' && (statusUnknown || (runningSiteCount ?? 0) > 0)" class="nav-count" :aria-label="statusUnknown ? '网站状态未知' : `${runningSiteCount ?? 0} 个网站运行中`">{{ statusUnknown ? '—' : runningSiteCount }}</span>
      </button>
    </nav>

    <div class="sidebar-spacer" />

    <div class="sidebar-footnote">
      <div class="sidebar-connection">
        <span class="status-dot" aria-hidden="true" />
        <span class="footnote-label">本地服务已连接</span>
      </div>
      <div class="sidebar-version">
        <span class="footnote-meta">v{{ appVersion }} preview</span>
        <button class="text-button" type="button" aria-haspopup="dialog" @click="emit('update', $event)">
          {{ updateLabel ?? '检查 MEnv 更新' }}
        </button>
      </div>
    </div>
  </aside>
</template>

<style scoped>
.sidebar { position: sticky; top: 0; align-self: flex-start; }
.sidebar-footnote { display: grid; gap: 0.18rem; }
.sidebar-connection, .sidebar-version { display: flex; align-items: center; flex-wrap: wrap; gap: 0.25rem 0.5rem; }
.sidebar-version .footnote-meta { color: var(--muted); margin: 0; }
.sidebar-version .text-button { min-height: 1.65rem; text-align: left; }
@media (max-width: 780px) {
  .sidebar { flex-wrap: wrap; row-gap: 0.45rem; }
  .sidebar-footnote { flex: 0 0 100%; padding: 0.2rem 0 0; }
  .sidebar-connection { display: none; }
  .sidebar-version { justify-content: space-between; }
}
</style>
