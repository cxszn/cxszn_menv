<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';
import type { RuntimeService } from '../types/runtime';

const props = defineProps<{
  serverId: string;
  siteName?: string | undefined;
  readLog: RuntimeService['readPhpServerLog'];
  preview: boolean;
  describeError: (error: unknown, fallback: string) => string;
}>();
const emit = defineEmits<{ close: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);
const loading = ref(false);
const error = ref('');
const log = ref('');

async function load() {
  if (loading.value) return;
  loading.value = true;
  error.value = '';
  try {
    log.value = await props.readLog(props.serverId);
  } catch (cause) {
    error.value = props.describeError(cause, '无法读取本地服务日志');
  } finally {
    loading.value = false;
  }
}

onMounted(() => {
  dialog.value?.showModal();
  void load();
});
onBeforeUnmount(() => dialog.value?.close());
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm web-service-dialog" aria-labelledby="php-server-log-title"
    @cancel.prevent="emit('close')">
    <h2 id="php-server-log-title">{{ siteName ? `${siteName} · 网站日志` : '本地网站日志' }}</h2>
    <p v-if="preview" class="dialog-copy">模拟预览</p>
    <p v-if="error" class="inline-alert" role="alert">{{ error }}</p>
    <p v-if="loading || (!error && !log)" class="dialog-copy" role="status">{{ loading ? '正在读取日志…' : '暂无日志。' }}</p>
    <pre v-if="log" class="php-server-log" tabindex="0" aria-label="日志内容">{{ log }}</pre>
    <div class="dialog-actions web-dialog-actions">
      <button type="button" class="button secondary" :disabled="loading" @click="load">{{ error ? '重试' : '刷新日志' }}</button>
      <button type="button" class="button primary" autofocus @click="emit('close')">关闭</button>
    </div>
  </dialog>
</template>
