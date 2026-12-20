<script setup lang="ts">
import { computed } from 'vue';
import {
  activationLabels,
  availabilityLabels,
  familyLabels,
  healthLabels,
  isLegacyManagedPhpPath,
  managedPhpPath,
  manualPhpPath,
  type PhpChangeAction,
  type PhpFileAction,
  type RuntimeRecord,
} from '../types/runtime';
import StatusPill from './StatusPill.vue';
import { supportsBundledComposer } from '../services/phpVersions';

const props = defineProps<{
  runtime: RuntimeRecord;
  selected: boolean;
  command?: string | undefined;
  composerCommands?: string[] | undefined;
  isDefault?: boolean;
  busy?: boolean;
  fileAction?: PhpFileAction | undefined;
  filesBlocked?: boolean;
  upgradeVersion?: string | undefined;
  upgradeInstalled?: boolean;
  upgradeBlocked?: boolean;
  historyCount?: number;
  historyOpen?: boolean;
  historical?: boolean;
  rollbackVersion?: string | undefined;
  previous?: boolean;
  retained?: boolean;
  canClean?: boolean;
  siteCount?: number;
  runningSiteCount?: number;
}>();
const emit = defineEmits<{
  select: [];
  change: [action: PhpChangeAction, event: MouseEvent];
  configure: [tab: 'extensions' | 'ini', event: MouseEvent];
  files: [action: PhpFileAction, event: MouseEvent];
  upgrade: [event: MouseEvent];
  rollback: [event: MouseEvent];
  history: [];
  retain: [];
  viewSites: [];
}>();

const enabled = computed(() => props.runtime.activation === 'active');
const managedPath = computed(() => managedPhpPath(props.runtime));
const legacyLayout = computed(() => managedPath.value !== null && isLegacyManagedPhpPath(managedPath.value));
const available = computed(() => Boolean(props.runtime.path)
  && !['invalid-path', 'not-installed', 'unsupported'].includes(props.runtime.availability));
const changing = computed(() => props.runtime.activation === 'enabling' || props.runtime.activation === 'disabling'
  || props.runtime.operation === 'running' || props.runtime.operation === 'queued');
const primaryAction = computed<PhpChangeAction>(() => enabled.value && props.command ? 'disable' : 'enable');
const commandActions = computed<{ action: PhpChangeAction; label: string }[]>(() => {
  const actions: { action: PhpChangeAction; label: string }[] = [];
  actions.push({ action: 'enable', label: enabled.value ? '更新命令' : props.historical ? '切换' : '启用' });
  if (enabled.value) actions.push({ action: 'disable', label: '禁用' });
  if (enabled.value && !props.isDefault) actions.push({ action: 'set-default', label: '设为默认 php' });
  return actions;
});

function revealMenu(event: Event) {
  const details = event.currentTarget as HTMLDetailsElement;
  if (details.open) details.querySelector('.runtime-menu-actions')?.scrollIntoView({ block: 'nearest' });
}

function moveMenuFocus(event: KeyboardEvent) {
  const details = event.currentTarget as HTMLDetailsElement;
  if (event.key === 'Escape' && details.open) {
    event.stopPropagation();
    details.open = false;
    details.querySelector('summary')?.focus();
  }
  if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
  const buttons = Array.from(details.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
  if (!buttons.length) return;
  event.preventDefault();
  details.open = true;
  const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
  const next = event.key === 'ArrowDown' ? current + 1 : current < 0 ? buttons.length - 1 : current - 1;
  buttons[(next + buttons.length) % buttons.length]?.focus();
}

function closeMenu(event: MouseEvent) {
  const details = (event.currentTarget as HTMLElement | null)?.closest('details');
  if (details) {
    details.open = false;
    details.querySelector('summary')?.focus();
  }
}

const activationTone = (runtime: RuntimeRecord) => {
  if (runtime.activation === 'active') return 'active';
  if (runtime.activation === 'failed') return 'error';
  if (runtime.activation === 'enabling' || runtime.activation === 'disabling') return 'warning';
  return 'neutral';
};

const healthTone = (runtime: RuntimeRecord) => {
  if (runtime.health === 'healthy') return 'success';
  if (runtime.health === 'error') return 'error';
  if (runtime.health === 'unknown') return 'neutral';
  return 'warning';
};
</script>

<template>
  <article :id="`runtime-row-${runtime.id}`" class="runtime-row" :class="{ selected, 'managed-runtime': managedPath }" role="listitem" :aria-busy="busy || changing">
    <button class="runtime-main" type="button" :aria-pressed="selected" :disabled="Boolean(fileAction)" @click="emit('select')">
      <span class="runtime-logo" :class="`family-${runtime.family}`" aria-hidden="true">
        {{ runtime.family === 'php' ? 'php' : runtime.family === 'python' ? 'Py' : runtime.family.slice(0, 2).toUpperCase() }}
      </span>
      <span class="runtime-title">
        <span class="runtime-name-line">
          <strong>{{ familyLabels[runtime.family] }} {{ runtime.version }}</strong>
          <span v-if="runtime.eol" class="legacy-label">legacy</span>
          <span v-if="upgradeVersion" class="runtime-update-target" :aria-label="`可升级至 ${upgradeVersion}`">→ {{ upgradeVersion }}</span>
        </span>
        <span class="runtime-meta">
          {{ runtime.architecture }}<template v-if="runtime.ts"> · {{ runtime.ts.toUpperCase() }}</template>
        </span>
        <span v-if="runtime.path" class="runtime-meta runtime-path" :title="runtime.path">{{ runtime.path }}</span>
      </span>
    </button>

    <div class="runtime-statuses" role="group" aria-label="环境状态">
      <StatusPill :label="legacyLayout ? '托管 · 旧目录' : availabilityLabels[runtime.availability]" :tone="runtime.availability === 'managed' ? 'success' : 'warning'" compact />
      <StatusPill :label="enabled && command ? `已启用 · ${command}` : activationLabels[runtime.activation]" :tone="activationTone(runtime)" compact />
      <StatusPill v-if="enabled && isDefault" label="默认 php" tone="active" compact />
      <StatusPill v-if="enabled && runtime.family === 'php'"
        :label="composerCommands?.length ? composerCommands.join(' · ') : supportsBundledComposer(runtime.version) ? 'Composer 待更新命令' : 'Composer 不支持此 PHP'"
        :tone="composerCommands?.length ? 'active' : 'neutral'" title="随包 Composer 2.11.4 要求 PHP ≥ 7.2.5。已有版本可通过更新命令补齐。" compact />
      <StatusPill :label="healthLabels[runtime.health]" :tone="healthTone(runtime)" :title="runtime.detail" compact />
      <StatusPill v-if="previous" label="上一版本" tone="neutral" compact />
      <StatusPill v-if="retained" label="已保留" tone="neutral" compact />
      <StatusPill v-else-if="canClean" label="可清理" tone="neutral" compact />
      <StatusPill v-if="fileAction" :label="fileAction === 'migrate' ? '迁移中' : '卸载中'" tone="warning" compact />
      <button v-if="runtime.family === 'php' && siteCount" type="button" class="text-button"
        :aria-label="`查看 PHP ${runtime.version} 的 ${siteCount ?? 0} 个关联网站，运行中 ${runningSiteCount ?? 0}`"
        @click="emit('viewSites')">关联网站 {{ siteCount ?? 0 }} · 运行中 {{ runningSiteCount ?? 0 }}</button>
    </div>

    <div class="runtime-action">
      <span v-if="runtime.family !== 'php'" class="active-caption">仅检测</span>
      <template v-else-if="managedPath">
        <button v-if="upgradeVersion" type="button" class="button primary compact-button" :disabled="busy || changing || upgradeBlocked" @click="emit('upgrade', $event)">
          {{ upgradeInstalled ? '直接切换' : '升级' }}
        </button>
        <button v-else-if="previous" type="button" class="text-button" :disabled="busy || changing || upgradeBlocked" @click="emit('rollback', $event)">回退</button>
        <button v-else type="button" class="text-button" :disabled="busy || changing || !available" @click="emit('change', primaryAction, $event)">
          {{ busy || changing ? '处理中…' : commandActions.find(({ action }) => action === primaryAction)?.label }}
        </button>
        <button v-if="historyCount" type="button" class="text-button" :aria-expanded="Boolean(historyOpen)" :aria-controls="`runtime-history-${runtime.id}`" @click="emit('history')">
          历史版本 ({{ historyCount }}) <span aria-hidden="true">{{ historyOpen ? '▴' : '▾' }}</span>
        </button>
      </template>
      <template v-else>
        <button
          type="button"
          class="text-button"
          :disabled="busy || changing || !available"
          @click="emit('change', 'enable', $event)"
        >
          {{ busy || changing ? '处理中…' : enabled ? '更新命令' : '启用' }}
        </button>
        <button v-if="enabled && !isDefault" type="button" class="text-button" :disabled="busy || changing || !available" @click="emit('change', 'set-default', $event)">
          设为默认 php
        </button>
        <button v-if="enabled" type="button" class="text-button" :disabled="busy || changing" @click="emit('change', 'disable', $event)">禁用</button>
        <button v-if="available" type="button" class="text-button runtime-config" :disabled="busy || changing" @click="emit('configure', 'extensions', $event)">扩展</button>
        <button v-if="available" type="button" class="text-button runtime-config" :disabled="busy || changing" @click="emit('configure', 'ini', $event)">php.ini</button>
        <button v-if="manualPhpPath(runtime)" type="button" class="text-button runtime-danger"
          :aria-label="'卸载 PHP ' + runtime.version" :disabled="busy || changing || filesBlocked" @click="emit('files', 'uninstall', $event)">卸载</button>
      </template>
      <details v-if="runtime.family === 'php' && managedPath" class="runtime-menu" name="php-runtime-actions" @toggle="revealMenu" @keydown="moveMenuFocus">
        <summary class="text-button" :aria-label="`PHP ${runtime.version} 更多操作`">更多 <span aria-hidden="true">⋯</span></summary>
        <div class="runtime-menu-actions">
          <template v-if="managedPath">
            <button v-if="rollbackVersion" type="button" class="text-button" :disabled="busy || changing || upgradeBlocked" @click="closeMenu($event); emit('rollback', $event)">回退到 {{ rollbackVersion }}</button>
            <button v-for="{ action, label } in commandActions.filter(({ action }) => upgradeVersion || previous || action !== primaryAction)" :key="action"
              type="button" class="text-button" :disabled="busy || changing || (action !== 'disable' && !available)" @click="closeMenu($event); emit('change', action, $event)">{{ label }}</button>
            <button v-if="available" type="button" class="text-button runtime-config" :disabled="busy || changing" @click="closeMenu($event); emit('configure', 'extensions', $event)">扩展</button>
            <button v-if="available" type="button" class="text-button runtime-config" :disabled="busy || changing" @click="closeMenu($event); emit('configure', 'ini', $event)">php.ini</button>
            <button type="button" class="text-button" :disabled="busy || changing" @click="emit('retain')">{{ retained ? '取消保留' : '保留此版本' }}</button>
            <button v-if="legacyLayout" type="button" class="text-button runtime-config"
              :aria-label="'迁移 PHP ' + runtime.version + ' 到客户端目录'" :disabled="busy || changing || filesBlocked"
              @click="closeMenu($event); emit('files', 'migrate', $event)">迁移到客户端目录</button>
            <button v-if="!retained" type="button" class="text-button runtime-danger"
              :aria-label="'卸载 PHP ' + runtime.version" :disabled="busy || changing || filesBlocked"
              @click="closeMenu($event); emit('files', 'uninstall', $event)">{{ historical ? '清理此版本' : '卸载' }}</button>
          </template>
        </div>
      </details>
    </div>
  </article>
</template>
