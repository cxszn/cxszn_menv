<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import type { PhpChangeAction, PhpCommandChange, RuntimeRecord } from '../types/runtime';
import { composerCommandEffects } from '../services/environmentPresentation';
import { supportsBundledComposer } from '../services/phpVersions';

const props = defineProps<{
  runtime: RuntimeRecord;
  action: PhpChangeAction;
  commands: PhpCommandChange;
  runtimeLabels: Record<string, string>;
  previousBindings?: Record<string, string>;
  replacedPath?: string | null;
  updating?: boolean;
  syncCommands?: boolean;
  busy?: boolean;
  error?: string;
}>();
const emit = defineEmits<{ cancel: []; confirm: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);

const target = computed(() => `PHP ${props.runtime.version}`);
const composerEffects = computed(() => composerCommandEffects(props.previousBindings ?? {}, props.commands.bindings, props.runtimeLabels));
const title = computed(() => {
  if (props.action === 'disable') return `禁用 ${target.value}？`;
  if (props.action === 'set-default') return `将 ${target.value} 设为默认 php？`;
  if (props.updating) return `更新 ${target.value} 的命令？`;
  return `启用 ${target.value}？`;
});
const confirmLabel = computed(() => {
  if (props.action === 'disable') return '确认禁用';
  if (props.action === 'set-default') return '确认设置默认';
  return props.updating ? '确认更新命令' : '确认启用';
});

const commandEffect = computed(() => {
  const { command, replacedRuntimeId, bindings } = props.commands;
  if (props.action === 'disable') {
    const remainingRuntime = bindings?.[command];
    return remainingRuntime
      ? `${command} 将指向 ${runtimeLabel(remainingRuntime)}，其他已启用的 PHP 版本会保留。`
      : `将移除 MEnv 的 ${command} 映射，其他已启用的 PHP 版本会保留。`;
  }
  if (replacedRuntimeId) return `${command} 将从 ${runtimeLabel(replacedRuntimeId)} 改为 ${runtimeLabel(props.runtime.id)}。`;
  if (props.action === 'set-default') return '已启用的 PHP 版本命令会保留。';
  if (props.updating) {
    const names = Object.keys(bindings ?? {}).filter((name) =>
      bindings?.[name] === props.runtime.id && (name.startsWith('php') || props.previousBindings?.[name] === props.runtime.id));
    if (names.length) return `将更新 ${target.value} 的 ${names.join('、')} 命令。`;
  }
  return `将在当前用户环境中为 ${target.value} 发布 ${command} 命令。`;
});

const defaultEffect = computed(() => {
  const { previousDefaultId, defaultId } = props.commands;
  if (defaultId === previousDefaultId) return '';
  if (!defaultId) return '还将移除 MEnv 的默认 php 映射。其他工具仍可能提供 php。';
  if (!previousDefaultId) return `MEnv 默认 php 将指向 ${runtimeLabel(defaultId)}。`;
  return `MEnv 默认 php 将从 ${runtimeLabel(previousDefaultId)} 改为 ${runtimeLabel(defaultId)}。`;
});

function runtimeLabel(id: string) {
  return props.runtimeLabels[id] ?? id;
}

onMounted(() => dialog.value?.showModal());
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm" aria-labelledby="confirm-title" aria-describedby="confirm-copy" @cancel.prevent="!busy && emit('cancel')">
    <h2 id="confirm-title">{{ title }}</h2>
    <div id="confirm-copy" class="dialog-copy">
      <p>{{ commandEffect }}</p>
      <p v-if="defaultEffect">{{ defaultEffect }}</p>
      <p v-for="effect in composerEffects" :key="effect">{{ effect }}</p>
      <p v-if="action !== 'disable' && !supportsBundledComposer(runtime.version)">Composer 2.11.4 要求 PHP ≥ 7.2.5，此版本不提供 Composer 命令。</p>
      <p v-if="syncCommands && action !== 'disable'">此次还会同步旧记录中已启用 PHP 的版本命令。</p>
      <p>新开终端可使用更新后的命令。已运行的 PHP 进程继续运行。</p>
    </div>
    <div v-if="runtime.path" class="dialog-plan">
      <div><span>目标路径</span><strong>{{ runtime.path }}</strong></div>
      <div v-if="replacedPath"><span>被替代路径</span><strong>{{ replacedPath }}</strong></div>
    </div>
    <p v-if="error" class="inline-alert" role="alert">{{ error }}</p>
    <div class="dialog-actions">
      <button type="button" class="button secondary" autofocus :disabled="busy" @click="emit('cancel')">取消</button>
      <button type="button" class="button primary" :disabled="busy" @click="emit('confirm')">
        {{ busy ? '正在应用…' : confirmLabel }}
      </button>
    </div>
  </dialog>
</template>
