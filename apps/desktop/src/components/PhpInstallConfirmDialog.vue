<script setup lang="ts">
import { onMounted, ref } from 'vue';
import type { RuntimeCatalogArtifact } from '../types/runtime';

defineProps<{
  artifact: RuntimeCatalogArtifact;
  installDirectory: string;
  busy?: boolean;
  cancelling?: boolean;
  error?: string;
}>();

const emit = defineEmits<{ cancel: []; confirm: []; dismiss: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);
onMounted(() => dialog.value?.showModal());
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm" aria-labelledby="install-confirm-title" aria-describedby="install-confirm-copy" @cancel.prevent="!busy && emit('cancel')">
      <div class="dialog-icon" aria-hidden="true">↓</div>
      <p class="eyebrow">确认下载与安装</p>
      <h2 id="install-confirm-title">下载并安装 PHP {{ artifact.version }}？</h2>
      <p id="install-confirm-copy" class="dialog-copy">
        MEnv 会从已验证的来源下载，校验大小与 SHA-256 后安装并初始化 php.ini。安装完成后保持未启用。
      </p>
      <div class="dialog-plan">
        <div><span>架构</span><strong>{{ artifact.architecture }} · {{ artifact.threadSafety.toUpperCase() }}</strong></div>
        <div><span>来源</span><strong>{{ artifact.fileName ?? '签名 catalog artifact' }}</strong></div>
        <div><span>安装目录</span><strong class="confirm-path">{{ installDirectory }}</strong></div>
        <div><span>可执行文件</span><strong class="confirm-path">{{ installDirectory + '\\php.exe' }}</strong></div>
        <div><span>php.ini</span><strong class="confirm-path">{{ installDirectory + '\\php.ini' }}</strong></div>
      </div>
      <div v-if="error" class="catalog-error" role="alert"><span aria-hidden="true">!</span><span>{{ error }}</span></div>
      <div class="dialog-actions">
        <button v-if="error" type="button" class="button ghost" :disabled="busy" @click="emit('dismiss')">关闭（保留计划）</button>
        <button type="button" class="button secondary" autofocus :disabled="busy" @click="emit('cancel')">{{ cancelling ? '正在取消…' : '取消' }}</button>
        <button type="button" class="button primary" :disabled="busy" @click="emit('confirm')">
          {{ busy && !cancelling ? '正在下载并校验…' : '确认下载' }}
        </button>
      </div>
  </dialog>
</template>
