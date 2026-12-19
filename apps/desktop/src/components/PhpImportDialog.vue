<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { TauriRuntimeError } from '../services/tauriRuntimeService';
import type { EnvironmentSnapshot, RuntimeRecord, RuntimeRegistrationPlan, RuntimeService } from '../types/runtime';

const props = defineProps<{
  runtimes: RuntimeRecord[];
  service: RuntimeService;
  describeError: (error: unknown, fallback: string) => string;
}>();
const emit = defineEmits<{ cancel: []; imported: [snapshot: EnvironmentSnapshot, runtime: RuntimeRecord] }>();

const dialog = ref<HTMLDialogElement | null>(null);
const pathInput = ref<HTMLInputElement | null>(null);
const confirmButton = ref<HTMLButtonElement | null>(null);
const path = ref('');
const plan = ref<RuntimeRegistrationPlan | null>(null);
const busy = ref<'validate' | 'apply' | null>(null);
const error = ref('');
const duplicatePathMessage = '此 PHP 路径已登记或托管，可在「环境管理」查看。';

function discardPlan() {
  if (plan.value) props.service.cancelPhpRegister(plan.value.planId);
  plan.value = null;
}

watch(path, () => {
  discardPlan();
  error.value = '';
}, { flush: 'sync' });
onMounted(() => dialog.value?.showModal());
onBeforeUnmount(() => {
  discardPlan();
  dialog.value?.close();
});

function alreadyRegistered(executable: string, runtimeId?: string) {
  const comparable = executable.replaceAll('/', '\\').toLowerCase();
  return props.runtimes.some(({ id, family, source, path: saved }) => family === 'php' && source !== 'detected-unmanaged'
    && (id === runtimeId || saved?.replaceAll('/', '\\').toLowerCase() === comparable));
}

async function validate() {
  const input = path.value.trim();
  if (!input || busy.value || plan.value) return;
  if (alreadyRegistered(input)) {
    error.value = duplicatePathMessage;
    pathInput.value?.focus();
    return;
  }
  busy.value = 'validate';
  error.value = '';
  try {
    const verified = await props.service.planPhpRegister(input);
    const { runtime } = verified;
    if (!runtime.path || runtime.family !== 'php' || runtime.availability !== 'manual' || runtime.health === 'error') {
      props.service.cancelPhpRegister(verified.planId);
      error.value = '无法验证此 PHP，请检查路径并确认该版本可正常运行。';
    } else if (alreadyRegistered(runtime.path, runtime.id)) {
      props.service.cancelPhpRegister(verified.planId);
      error.value = duplicatePathMessage;
    } else {
      plan.value = verified;
    }
  } catch (cause) {
    error.value = props.describeError(cause, 'PHP 路径验证失败');
  } finally {
    busy.value = null;
  }
  await nextTick();
  (plan.value ? confirmButton.value : pathInput.value)?.focus();
}

async function apply() {
  const verified = plan.value;
  if (!verified || busy.value) return;
  busy.value = 'apply';
  error.value = '';
  try {
    const snapshot = await props.service.applyPhpRegister(verified.planId);
    plan.value = null;
    emit('imported', snapshot, verified.runtime);
  } catch (cause) {
    if (cause instanceof TauriRuntimeError && (cause.code === 'PLAN_STALE' || cause.code === 'PLAN_EXPIRED')) {
      discardPlan();
      error.value = '验证结果已失效，请重新验证路径。';
    } else {
      error.value = props.describeError(cause, 'PHP 登记未完成');
    }
  } finally {
    busy.value = null;
  }
}
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm php-import-dialog" aria-labelledby="php-import-title"
    aria-describedby="php-import-copy" @cancel.prevent="!busy && emit('cancel')">
    <h2 id="php-import-title">手动导入 PHP</h2>
    <p id="php-import-copy" class="dialog-copy">输入 php.exe 的绝对路径。登记不会复制文件或自动启用 PHP。</p>
    <div class="manual-path-form">
      <label for="php-import-path">php.exe 路径</label>
      <div class="manual-path-row">
        <input id="php-import-path" ref="pathInput" v-model="path" type="text" autofocus spellcheck="false" autocomplete="off"
          placeholder="例如 R:\App\Env\php\php8.5.11\php.exe" :disabled="Boolean(busy)" :aria-invalid="Boolean(error && !plan)"
          @keydown.enter.prevent="validate" />
        <button type="button" class="button secondary" :disabled="Boolean(busy || plan) || !path.trim()" @click="validate">
          {{ busy === 'validate' ? '正在验证…' : '验证路径' }}
        </button>
      </div>
    </div>
    <p v-if="error" class="inline-alert confirm-path" role="alert">{{ error }}</p>
    <div v-if="plan" class="dialog-plan" role="group" aria-label="验证结果">
      <div><span>版本</span><strong>PHP {{ plan.runtime.version }}</strong></div>
      <div><span>架构</span><strong>{{ plan.runtime.architecture === 'unknown' ? '未知' : plan.runtime.architecture }}</strong></div>
      <div><span>线程安全</span><strong>{{ plan.runtime.ts?.toUpperCase() ?? '未知' }}</strong></div>
      <div><span>完整路径</span><strong class="confirm-path">{{ plan.runtime.path }}</strong></div>
    </div>
    <div class="dialog-actions">
      <button type="button" class="button secondary" :disabled="Boolean(busy)" @click="emit('cancel')">取消</button>
      <button ref="confirmButton" type="button" class="button primary" :disabled="Boolean(busy) || !plan" @click="apply">{{ busy === 'apply' ? '正在登记…' : '确认登记' }}</button>
    </div>
  </dialog>
</template>
