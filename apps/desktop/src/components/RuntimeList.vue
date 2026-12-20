<script setup lang="ts">
import { computed, ref } from 'vue';
import { comparePhpVersions, latestPhpUpgrade, matchesPhpArtifact, type RuntimeGroup } from '../services/phpVersions';
import type { PhpChangeAction, PhpFileAction, RuntimeCatalogArtifact, RuntimeRecord } from '../types/runtime';
import RuntimeRow from './RuntimeRow.vue';

const props = defineProps<{
  groups: RuntimeGroup[];
  artifacts: RuntimeCatalogArtifact[];
  commands: Record<string, string>;
  composerCommands?: Record<string, string[]>;
  defaultId: string | null;
  selectedId: string | null;
  pendingId: string | null;
  changingFiles: { runtime: RuntimeRecord; action: PhpFileAction } | null;
  filesBlocked: (runtime: RuntimeRecord) => boolean;
  retainedIds: Set<string>;
  upgradeBlocked: boolean;
  siteCount: (runtime: RuntimeRecord) => number;
  runningSiteCount: (runtime: RuntimeRecord) => number;
}>();

const emit = defineEmits<{
  select: [runtime: RuntimeRecord];
  change: [runtime: RuntimeRecord, action: PhpChangeAction, event: MouseEvent];
  configure: [runtime: RuntimeRecord, tab: 'extensions' | 'ini', event: MouseEvent];
  files: [runtime: RuntimeRecord, action: PhpFileAction, event: MouseEvent];
  upgrade: [runtime: RuntimeRecord, artifact: RuntimeCatalogArtifact, event: MouseEvent];
  rollback: [source: RuntimeRecord, target: RuntimeRecord, event: MouseEvent];
  retain: [runtime: RuntimeRecord];
  viewSites: [runtime: RuntimeRecord];
}>();

const expanded = ref(new Set(props.groups
  .filter((group) => group.history.some(({ id }) => id === props.selectedId))
  .map(({ key }) => key)));
const rows = computed(() => props.groups.map((group) => {
  const upgrade = latestPhpUpgrade(group.current, props.artifacts);
  return {
    ...group, upgrade,
    upgradeInstalled: Boolean(upgrade && group.history.some((runtime) => matchesPhpArtifact(runtime, upgrade))),
    cleanupIds: new Set(group.history.filter((runtime) => runtime.id !== group.rollback?.id
      && comparePhpVersions(runtime.version, group.current.version) < 0
      && !props.retainedIds.has(runtime.id) && !props.filesBlocked(runtime)).map(({ id }) => id)),
  };
}));

function toggleGroup(key: string) {
  if (expanded.value.has(key)) expanded.value.delete(key);
  else expanded.value.add(key);
}
</script>

<template>
  <div>
    <div v-for="group in rows" :key="group.key" class="runtime-group" role="presentation">
      <div v-for="historical in [false, true]" :key="String(historical)" role="presentation"
        :id="historical ? `runtime-history-${group.current.id}` : undefined" :class="{ 'runtime-history': historical }"
        :hidden="historical && (!group.history.length || !expanded.has(group.key))">
        <RuntimeRow
          v-for="runtime in historical ? (expanded.has(group.key) ? group.history : []) : [group.current]" :key="runtime.id"
          :runtime="runtime"
          :selected="selectedId === runtime.id"
          :command="commands[runtime.id]"
          :composer-commands="composerCommands?.[runtime.id]"
          :is-default="defaultId === runtime.id"
          :busy="pendingId === runtime.id || changingFiles?.runtime.id === runtime.id"
          :file-action="changingFiles?.runtime.id === runtime.id ? changingFiles.action : undefined"
          :files-blocked="filesBlocked(runtime)"
          :upgrade-version="historical ? undefined : group.upgrade?.version"
          :upgrade-installed="group.upgradeInstalled"
          :upgrade-blocked="upgradeBlocked || filesBlocked(runtime) || Boolean(group.rollback && filesBlocked(group.rollback))"
          :history-count="historical ? 0 : group.history.length"
          :history-open="expanded.has(group.key)"
          :historical="historical"
          :rollback-version="historical ? undefined : group.rollback?.version"
          :previous="historical && runtime.id === group.rollback?.id"
          :retained="retainedIds.has(runtime.id)"
          :can-clean="group.cleanupIds.has(runtime.id)"
          :site-count="siteCount(runtime)"
          :running-site-count="runningSiteCount(runtime)"
          @select="emit('select', runtime)"
          @change="(action, event) => emit('change', runtime, action, event)"
          @configure="(tab, event) => emit('configure', runtime, tab, event)"
          @files="(action, event) => emit('files', runtime, action, event)"
          @upgrade="(event) => group.upgrade && emit('upgrade', group.current, group.upgrade, event)"
          @rollback="(event) => group.rollback && emit('rollback', group.current, group.rollback, event)"
          @history="toggleGroup(group.key)"
          @retain="emit('retain', runtime)"
          @view-sites="emit('viewSites', runtime)"
        />
      </div>
    </div>
  </div>
</template>
