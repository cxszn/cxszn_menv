<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import { canUpgradeTo, groupPhpCatalog, isInstallable, matchesPhpArtifact, type RuntimeGroup } from '../services/phpVersions';
import { managedPhpPath, type RuntimeCatalogArtifact, type RuntimeRecord } from '../types/runtime';

const props = defineProps<{
  open: boolean;
  artifacts: RuntimeCatalogArtifact[];
  runtimes?: RuntimeRecord[];
  groups?: RuntimeGroup[];
  loading?: boolean;
  busyArtifactId?: string | null;
  error?: string;
  refreshStatus?: string;
}>();

const emit = defineEmits<{
  cancel: [];
  refresh: [];
  install: [artifact: RuntimeCatalogArtifact];
  upgrade: [source: RuntimeRecord, artifact: RuntimeCatalogArtifact];
}>();

const dialog = ref<HTMLDialogElement | null>(null);
const showArchives = ref(false);
const expanded = ref(new Set<string>());
const archives = computed(() => groups.value.filter(({ archival }) => archival).length);
const groups = computed(() => groupPhpCatalog(props.artifacts).map((group) => ({
  ...group,
  entries: [catalogEntry(group.featured, true), ...group.history.map((artifact) => catalogEntry(artifact, false))],
})));

function catalogEntry(artifact: RuntimeCatalogArtifact, featured: boolean) {
  const matches = props.runtimes?.filter((runtime) => matchesPhpArtifact(runtime, artifact));
  const installed = matches ? matches.some((runtime) => managedPhpPath(runtime)) : artifact.installed;
  const source = featured ? props.groups?.find(({ current }) => canUpgradeTo(current, artifact))?.current : undefined;
  const external = matches?.some((runtime) => !managedPhpPath(runtime));
  return { artifact, source, installed, external };
}

function toggleHistory(key: string) {
  if (expanded.value.has(key)) expanded.value.delete(key);
  else expanded.value.add(key);
}

watch(
  () => props.open,
  async (open) => {
    if (open) {
      await nextTick();
      dialog.value?.showModal();
    } else {
      showArchives.value = false;
      expanded.value.clear();
    }
  },
  { immediate: true, flush: 'post' },
);

function lifecycleLabel(artifact: RuntimeCatalogArtifact): string {
  if (artifact.officialOnly) return '待 MEnv 签名';
  if (artifact.lifecycle === 'eol') return 'EOL · 已停止安全更新';
  if (artifact.lifecycle === 'archival') return '归档版本';
  if (artifact.lifecycle === 'revoked') return '已撤销';
  return '支持中';
}

function lifecycleTone(artifact: RuntimeCatalogArtifact): 'success' | 'warning' | 'danger' {
  if (artifact.officialOnly) return 'warning';
  if (artifact.lifecycle === 'supported') return 'success';
  if (artifact.lifecycle === 'revoked') return 'danger';
  return 'warning';
}

function formatSize(sizeBytes?: number): string {
  if (!sizeBytes) return '大小由安装器校验';
  return `${(sizeBytes / 1024 / 1024).toFixed(1)} MB`;
}
</script>

<template>
  <dialog v-if="open" ref="dialog" class="catalog-dialog" aria-labelledby="php-catalog-title" aria-describedby="php-catalog-copy" @cancel.prevent="emit('cancel')">
      <div class="dialog-header">
        <div>
          <h2 id="php-catalog-title">下载 PHP 版本</h2>
        </div>
        <button type="button" class="icon-button subtle" aria-label="关闭 PHP 版本目录" :disabled="Boolean(busyArtifactId)" autofocus @click="emit('cancel')">×</button>
      </div>
      <p id="php-catalog-copy" class="dialog-copy">
        仅可安装 MEnv 签名清单中的版本。独立安装后保持未启用。
      </p>

      <div v-if="error" class="catalog-error" role="alert">
        <span aria-hidden="true">!</span>
        <span>{{ error }}</span>
      </div>
      <div v-if="loading && !artifacts.length" class="catalog-loading" role="status">
        正在读取 PHP 版本列表…
      </div>
      <div v-else-if="!artifacts.length" class="catalog-empty" role="status">
        暂无可用的 PHP 版本。请稍后重新读取清单。
      </div>
      <ul v-else class="catalog-list" aria-label="PHP 版本" tabindex="0">
        <template v-for="archival in [false, true]" :key="String(archival)">
          <li v-if="archival && archives" class="catalog-archive-control">
            <button type="button" class="text-button" :aria-expanded="showArchives" @click="showArchives = !showArchives">
              EOL 与归档分支 ({{ archives }}) <span aria-hidden="true">{{ showArchives ? '▴' : '▾' }}</span>
            </button>
          </li>
          <li v-for="group in groups.filter((item) => item.archival === archival && (!archival || showArchives))" :key="group.key" class="catalog-group">
            <template v-for="({ artifact, source, installed, external }, index) in group.entries" :key="artifact.artifactId">
              <div v-if="index === 0 || expanded.has(group.key)" class="catalog-item" :class="{ 'catalog-featured': index === 0 && isInstallable(artifact) }">
                <div class="catalog-item-main">
                  <div class="catalog-item-title">
                    <strong>PHP {{ artifact.version }}</strong>
                    <span v-if="index === 0 && isInstallable(artifact)" class="catalog-installed">最新签名版</span>
                  </div>
                  <span class="catalog-item-meta">
                    {{ artifact.architecture }} · {{ artifact.threadSafety.toUpperCase() }}<template v-if="!artifact.officialOnly"> · {{ formatSize(artifact.sizeBytes) }}</template>
                  </span>
                  <span v-if="artifact.fileName && !artifact.officialOnly" class="catalog-item-source" :title="artifact.fileName">{{ artifact.fileName }}</span>
                </div>
                <div class="catalog-item-side">
                  <span class="catalog-lifecycle" :class="`catalog-${lifecycleTone(artifact)}`">{{ lifecycleLabel(artifact) }}</span>
                  <span v-if="installed" class="catalog-installed">已安装</span>
                  <button v-if="source || (!installed && !artifact.officialOnly)" type="button" class="button catalog-download"
                    :class="source ? 'primary' : 'secondary'" :disabled="!isInstallable(artifact) || Boolean(busyArtifactId)"
                    @click="source ? emit('upgrade', source, artifact) : emit('install', artifact)">
                    <span v-if="busyArtifactId === artifact.artifactId" class="button-spinner" aria-hidden="true" />
                    {{ busyArtifactId === artifact.artifactId ? '准备中…' : !isInstallable(artifact) ? '不可用'
                      : source ? installed ? '直接切换' : `升级至 ${artifact.version}` : external ? '安装托管版' : '下载并安装' }}
                  </button>
                  <button v-if="source && external && !installed" type="button" class="text-button" :disabled="Boolean(busyArtifactId)"
                    @click="emit('install', artifact)">安装托管版</button>
                </div>
              </div>
              <template v-if="index === 0">
                <p v-if="group.official.length" class="catalog-official">官网已发布 {{ group.official.map(({ version }) => version).join('、') }}，等待 MEnv 签名。</p>
                <button v-if="group.history.length" type="button" class="text-button catalog-history-control"
                  :aria-expanded="expanded.has(group.key)" @click="toggleHistory(group.key)">
                  历史版本 ({{ group.history.length }}) <span aria-hidden="true">{{ expanded.has(group.key) ? '▴' : '▾' }}</span>
                </button>
              </template>
            </template>
          </li>
        </template>
      </ul>

      <div class="catalog-footer">
        <span role="status">{{ refreshStatus }}</span>
        <button type="button" class="button ghost" :disabled="loading || Boolean(busyArtifactId)" @click="emit('refresh')">
          {{ loading ? '检查中…' : '检查 PHP 更新' }}
        </button>
      </div>
  </dialog>
</template>
