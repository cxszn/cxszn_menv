<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import type { RuntimeService, WebServerDiagnostic } from '../types/runtime';

const props = defineProps<{
  diagnose: RuntimeService['diagnoseWebServers'];
  preview: boolean;
  describeError: (error: unknown, fallback: string) => string;
}>();
const emit = defineEmits<{ close: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);
const results = ref<WebServerDiagnostic[]>([]);
const loading = ref(false);
const error = ref('');
const groups = computed(() => ['IIS', 'Apache', 'Nginx'].map((name) => ({
  name, result: results.value.find(({ server }) => server === name),
})));

onMounted(() => dialog.value?.showModal());
onBeforeUnmount(() => dialog.value?.close());

async function check() {
  if (loading.value) return;
  loading.value = true;
  error.value = '';
  results.value = [];
  try {
    results.value = await props.diagnose();
  } catch (cause) {
    error.value = props.describeError(cause, 'Web 服务诊断未完成');
  } finally {
    loading.value = false;
  }
}
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm web-service-dialog" aria-labelledby="web-server-diagnostics-title"
    aria-describedby="web-server-diagnostics-scope" @cancel.prevent="emit('close')">
    <h2 id="web-server-diagnostics-title">Web 服务诊断</h2>
    <p id="web-server-diagnostics-scope" class="dialog-copy">只读检查常用配置位置。结果只反映配置文件，服务运行状态未知。<template v-if="preview"> 当前为模拟预览。</template></p>
    <p v-if="error" class="inline-alert" role="alert">{{ error }}</p>
    <div class="web-server-diagnostic-list" :aria-busy="loading" role="status">
      <article v-for="{ name, result } in groups" :key="name" class="diagnostic-row">
        <div>
          <strong>{{ name }}</strong>
          <span v-if="loading">检查中…</span>
          <span v-else-if="!result">未检查</span>
          <span v-else-if="result.detected">发现配置<template v-if="result.readErrors.length"> · 有读取失败</template></span>
          <span v-else-if="result.readErrors.length">无法读取</span>
          <span v-else>常用位置未找到</span>
        </div>
        <details v-if="result">
          <summary>查看检查详情</summary>
          <div v-if="result.checkedPaths.length" class="diagnostic-detail"><strong>已检查路径</strong><ul><li v-for="path in result.checkedPaths" :key="path"><code>{{ path }}</code></li></ul></div>
          <div v-if="result.configPaths.length" class="diagnostic-detail"><strong>发现的配置</strong><ul><li v-for="path in result.configPaths" :key="path"><code>{{ path }}</code></li></ul></div>
          <div v-if="result.phpReferences.length" class="diagnostic-detail"><strong>PHP / FastCGI 引用（已脱敏）</strong><ul><li v-for="reference in result.phpReferences" :key="reference"><code>{{ reference }}</code></li></ul></div>
          <div v-if="result.readErrors.length" class="diagnostic-detail"><strong>读取失败</strong><ul><li v-for="failure in result.readErrors" :key="failure">{{ failure }}</li></ul></div>
          <div v-if="result.warnings.length" class="diagnostic-detail"><strong>警告</strong><ul><li v-for="warning in result.warnings" :key="warning">{{ warning }}</li></ul></div>
        </details>
      </article>
    </div>
    <div class="dialog-actions web-dialog-actions">
      <button type="button" class="button secondary" @click="emit('close')">关闭</button>
      <button type="button" class="button primary" autofocus :disabled="loading" @click="check">
        {{ loading ? '检查中…' : error ? '重试' : results.length ? '重新检查' : '开始检查' }}
      </button>
    </div>
  </dialog>
</template>
