<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';

defineProps<{
  title: string;
  description: string;
  confirmLabel: string;
  cancelLabel?: string;
  sourceLabel?: string;
  sourcePath?: string | null;
  sourceSha256?: string | null;
  targetPath?: string | null;
  targetLabel?: string;
  legacyPath?: string | null;
  busy?: boolean;
  confirmDisabled?: boolean;
  error?: string;
}>();

const emit = defineEmits<{ cancel: []; confirm: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);

onMounted(() => dialog.value?.showModal());
onBeforeUnmount(() => dialog.value?.close());
</script>

<template>
  <dialog
    ref="dialog"
    class="confirm-dialog ini-confirm"
    aria-labelledby="ini-confirm-title"
    aria-describedby="ini-confirm-copy"
    @cancel.prevent="!busy && emit('cancel')"
  >
    <h2 id="ini-confirm-title">{{ title }}</h2>
    <div class="ini-confirm-body">
      <p id="ini-confirm-copy" class="dialog-copy">{{ description }}</p>
      <dl v-if="sourcePath || sourceSha256 || targetPath || legacyPath" class="ini-confirm-paths">
        <dt v-if="sourcePath">{{ sourceLabel ?? '配置来源' }}</dt>
        <dd v-if="sourcePath">{{ sourcePath }}</dd>
        <dt v-if="sourceSha256">源文件 SHA-256</dt>
        <dd v-if="sourceSha256">{{ sourceSha256 }}</dd>
        <dt v-if="targetPath">{{ targetLabel ?? '保存到' }}</dt>
        <dd v-if="targetPath">{{ targetPath }}</dd>
        <dt v-if="legacyPath">旧版 AppData 配置</dt>
        <dd v-if="legacyPath">{{ legacyPath }}</dd>
      </dl>
      <slot />
      <p v-if="error" class="ini-confirm-error" role="alert">{{ error }}</p>
    </div>
    <div class="dialog-actions">
      <button type="button" class="button secondary" autofocus :disabled="busy" @click="emit('cancel')">{{ cancelLabel ?? '取消' }}</button>
      <button type="button" class="button primary" :disabled="busy || confirmDisabled" @click="emit('confirm')">{{ confirmLabel }}</button>
    </div>
  </dialog>
</template>

<style scoped>
.ini-confirm {
  max-width: calc(100vw - 3rem);
  max-height: calc(100dvh - 3rem);
  overflow: hidden;
  color: var(--text);
  background: var(--surface-raised);
  border-color: var(--border-light);
}
.ini-confirm[open] { display: flex; flex-direction: column; }
.ini-confirm::backdrop { background: rgb(0 0 0 / 56%); }
.ini-confirm-body { min-height: 0; overflow: auto; }
.dialog-copy { color: var(--muted-strong); }
.ini-confirm-paths {
  display: grid;
  gap: 0.25rem;
  margin: 0 0 1rem;
  padding: 0.75rem;
  border: 1px solid var(--border-light);
  border-radius: 0.4rem;
  background: var(--surface-soft);
}
.ini-confirm-paths dt { color: var(--muted-strong); font-size: 0.72rem; }
.ini-confirm-paths dd { margin: 0 0 0.45rem; overflow-wrap: anywhere; font: 0.73rem/1.5 var(--mono); }
.ini-confirm-paths dd:last-child { margin-bottom: 0; }
.ini-confirm-error { color: var(--red); font-size: 0.8rem; overflow-wrap: anywhere; }
.dialog-actions { flex: none; flex-wrap: wrap; padding-top: 0.5rem; }
</style>
