<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import type { PhpSite, PhpUpgradePlan, RuntimeRecord } from '../types/runtime';

const props = defineProps<{
  runtime: RuntimeRecord;
  plan: PhpUpgradePlan;
  busy: boolean;
  error: string;
  retained?: boolean;
  sites?: Pick<PhpSite, 'id' | 'name' | 'docroot' | 'port'>[];
}>();

const emit = defineEmits<{ cancel: []; confirm: [keepSource: boolean] }>();
const dialog = ref<HTMLDialogElement | null>(null);
const keepSource = ref(true);
const rollback = computed(() => props.plan.phpUpgrade.artifactId === null);
const verb = computed(() => rollback.value ? '回退' : props.plan.phpUpgrade.targetExists ? '切换' : '升级');
const defaultChange = computed(() => {
  const commands = props.plan.phpCommands;
  return commands && commands.previousDefaultId !== commands.defaultId
    ? `默认 php 将切换到 PHP ${props.plan.phpUpgrade.targetVersion}` : '默认 php 保持原设置';
});
onMounted(() => dialog.value?.showModal());
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm" aria-labelledby="php-upgrade-title" aria-describedby="php-upgrade-copy" @cancel.prevent="!busy && emit('cancel')">
    <h2 id="php-upgrade-title">{{ verb }} PHP {{ plan.phpUpgrade.sourceVersion }} → {{ plan.phpUpgrade.targetVersion }}？</h2>
    <div id="php-upgrade-copy" class="dialog-copy">
      <p v-if="plan.phpUpgrade.targetExists">使用目标版本已有的配置，无须下载。<template v-if="rollback">两个版本均保留。</template></p>
      <p v-else>下载并校验签名清单指定的版本，在新版本目录初始化 php.ini。有可继承的配置时，将同步其中兼容的设置。</p>
      <p>运行中的 PHP 进程不会停止。请在新终端中验证命令指向。</p>
      <p>网站绑定不会自动切换，已保存的网站（含已停止的网站）继续使用原 PHP 安装。</p>
      <template v-if="sites?.length">
        <p>以下网站继续使用 PHP {{ plan.phpUpgrade.sourceVersion }}：</p>
        <ul>
          <li v-for="site in sites" :key="site.id">{{ site.name }} · http://127.0.0.1:{{ site.port }}<br /><code class="confirm-path">{{ site.docroot }}</code></li>
        </ul>
      </template>
    </div>
    <div class="dialog-plan">
      <div><span>构建</span><strong>{{ runtime.architecture }} · {{ runtime.ts?.toUpperCase() }}</strong></div>
      <div><span>目标可执行文件</span><strong class="confirm-path">{{ plan.phpUpgrade.targetExecutable }}</strong></div>
      <div><span>php.ini 来源</span><strong class="confirm-path">{{ plan.phpUpgrade.configSource || '无' }}</strong></div>
      <div v-if="!plan.phpUpgrade.targetExists"><span>目标 php.ini</span><strong class="confirm-path">{{ plan.phpUpgrade.targetExecutable.replace(/php\.exe$/i, 'php.ini') }}</strong></div>
      <div><span>{{ plan.phpUpgrade.targetExists ? '目标 DLL' : '新版 DLL' }}</span><strong>{{ plan.phpUpgrade.extensions.join('、') || '未声明扩展' }}</strong></div>
      <div v-if="plan.phpUpgrade.externalExtensions.length"><span>外部扩展依赖</span><strong>{{ plan.phpUpgrade.externalExtensions.join('、') }}</strong></div>
      <div><span>启用状态</span><strong>{{ runtime.activation === 'active' ? `${plan.phpCommands?.command ?? 'PHP 命令'} 将指向目标版本` : '目标保持未启用' }}</strong></div>
      <div><span>默认 php</span><strong>{{ defaultChange }}</strong></div>
    </div>
    <p v-if="plan.phpUpgrade.externalExtensions.length" class="dialog-copy catalog-warning">第三方 DLL 不会复制。扩展指向外部路径或无法正常加载时，操作会停止。</p>
    <p v-else-if="!plan.phpUpgrade.targetExists" class="dialog-copy">第三方 DLL 不会复制。外部扩展路径或不兼容的配置会阻止升级。</p>
    <div v-if="!rollback" class="upgrade-retention">
      <label><input v-model="keepSource" type="checkbox" :disabled="busy || retained || Boolean(error)" /> 保留当前版本用于回退</label>
      <small v-if="retained">已手动保留。</small>
      <small v-else-if="!keepSource">{{ verb }}成功后将打开卸载确认，你仍可取消卸载。</small>
    </div>
    <div v-if="error" class="catalog-error" role="alert"><span aria-hidden="true">!</span><span>{{ error }} 请关闭并重新生成计划。</span></div>
    <div class="dialog-actions">
      <button type="button" class="button secondary" autofocus :disabled="busy" @click="emit('cancel')">{{ error ? '关闭' : '取消' }}</button>
      <button type="button" class="button primary" :disabled="busy || Boolean(error)" @click="emit('confirm', retained || keepSource)">
        {{ busy ? `正在${verb}…` : `确认${verb}` }}
      </button>
    </div>
  </dialog>
</template>
