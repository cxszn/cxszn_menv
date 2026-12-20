<script setup lang="ts">
import { computed, ref } from 'vue';
import { groupSiteExtensionRequirements } from '../services/siteEditor';
import type { PhpSiteExtensionReport, PhpSiteExtensionStatus } from '../types/runtime';

const props = defineProps<{ report: PhpSiteExtensionReport; canManage: boolean }>();
const emit = defineEmits<{ manage: [extension: string, event: MouseEvent] }>();
const statusLabel: Record<PhpSiteExtensionStatus, string> = {
  satisfied: '✓ 匹配',
  missing: '▲ 缺少（未加载）',
  versionMismatch: '▲ 版本不满足',
  needsReview: '◌ 需核对',
};
const includeDevelopment = ref(true);
const groups = computed(() => groupSiteExtensionRequirements(props.report.requirements, includeDevelopment.value));
const gaps = computed(() => groups.value.filter(({ status }) => status !== 'satisfied'));
const hasGaps = gaps.value.length > 0;
const filter = ref(hasGaps ? 'gaps' : 'all');
const visible = computed(() => filter.value === 'gaps' ? gaps.value : groups.value);
const hasDevelopment = computed(() => props.report.requirements.some(({ devOnly }) => devOnly));
</script>

<template>
  <div class="extension-results">
    <p v-if="report.iniPath" class="dialog-copy">探测使用 <code>{{ report.iniPath }}</code></p>
    <p v-for="warning in report.warnings" :key="warning" class="extension-warning" role="status">{{ warning }}</p>
    <p v-if="!report.requirements.length" class="dialog-copy" role="status">
      {{ report.warnings.length ? '未得到扩展需求，请查看检查提示。' : '未声明 ext-* 扩展需求。' }}
    </p>
    <details v-else :open="hasGaps">
      <summary>
        <span role="status">{{ groups.length }} 项扩展 · {{ groups.length - gaps.length }} 项匹配 · {{ gaps.length }} 项待处理</span>
      </summary>
      <div class="extension-filters">
        <div role="radiogroup" aria-label="筛选扩展检查结果">
          <label><input v-model="filter" type="radio" name="site-extensions-filter" value="all" />全部 {{ groups.length }}</label>
          <label><input v-model="filter" type="radio" name="site-extensions-filter" value="gaps" />仅看缺口 {{ gaps.length }}</label>
        </div>
        <label v-if="hasDevelopment"><input v-model="includeDevelopment" type="checkbox" />包含开发依赖</label>
      </div>
      <p v-if="!visible.length" class="dialog-copy" role="status">{{ groups.length ? '当前范围的扩展均匹配。' : '当前范围未声明扩展。' }}</p>
      <div v-else class="extension-results-scroll" role="region" aria-label="扩展需求明细" tabindex="0">
        <ul class="extension-list">
          <li v-for="group in visible" :key="group.extension" class="extension-row">
            <div class="extension-row-heading">
              <strong><code>ext-{{ group.extension }}</code></strong>
              <span :class="{ 'extension-warning': group.status !== 'satisfied' }">{{ statusLabel[group.status] }}</span>
              <button v-if="canManage && group.status !== 'satisfied'" type="button" class="text-button" aria-haspopup="dialog"
                :aria-label="`去扩展管理处理 ext-${group.extension}`" @click="emit('manage', group.extension, $event)">去扩展管理</button>
            </div>
            <ul class="extension-sources">
              <li v-for="(declaration, index) in group.declarations" :key="index">
                {{ declaration.devOnly ? '开发依赖' : '生产依赖' }} · {{ declaration.source }}
                · <code>{{ declaration.constraint }}</code> · {{ statusLabel[declaration.status] }}<template v-if="declaration.installedVersion">
                  · 已加载 {{ declaration.installedVersion }}
                </template>
              </li>
            </ul>
          </li>
        </ul>
      </div>
    </details>
  </div>
</template>

<style scoped>
.extension-results, .extension-row { display: grid; gap: 0.4rem; font-size: 0.75rem; overflow-wrap: anywhere; }
.extension-results p, .extension-list, .extension-sources { margin: 0; }
.extension-results summary { width: fit-content; cursor: pointer; }
.extension-filters, .extension-filters [role='radiogroup'], .extension-row-heading {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 0.35rem 0.65rem;
}
.extension-filters { margin-block: 0.4rem; }
.extension-filters label { display: inline-flex; align-items: center; gap: 0.25rem; }
.extension-filters input { accent-color: var(--cyan); }
.extension-results-scroll { max-height: 15rem; overflow: auto; }
.extension-results-scroll:focus-visible { outline: 2px solid var(--cyan); outline-offset: -2px; }
.extension-list { padding: 0; list-style: none; }
.extension-row { border-top: 1px solid var(--border-light); padding: 0.45rem 0.15rem; }
.extension-row-heading button { margin-inline-start: auto; }
.extension-sources { padding-inline-start: 1rem; color: var(--muted-strong); }
.extension-warning { color: var(--amber); }
@media (max-width: 60rem), (max-height: 40rem) {
  .extension-results-scroll { max-height: 190px; }
}
</style>
