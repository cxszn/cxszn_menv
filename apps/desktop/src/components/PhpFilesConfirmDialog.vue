<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import type { PhpFileAction, PhpFilePlan, PhpManualRemoval, PhpSite, RuntimeRecord } from '../types/runtime';
import { composerCommandEffects } from '../services/environmentPresentation';

const props = defineProps<{
  runtime: RuntimeRecord;
  plan: PhpFilePlan | null;
  action: PhpFileAction;
  previousBindings?: Record<string, string>;
  runtimeLabels?: Record<string, string>;
  cleanup?: boolean;
  manualRemoval?: PhpManualRemoval | undefined;
  loading?: boolean;
  busy?: boolean;
  stale?: boolean;
  error?: string;
  sitesByPid?: Map<number, { name: string; endpoint: string }>;
  savedSites?: Pick<PhpSite, 'id' | 'name' | 'docroot' | 'port'>[];
  preservedServers?: { serverId: string; name: string; endpoint: string; pid?: number }[];
}>();
const emit = defineEmits<{
  cancel: [];
  confirm: [planId: string, approvedPermanentDeletion: boolean];
  selectRemoval: [mode: PhpManualRemoval];
  refresh: [];
}>();
const dialog = ref<HTMLDialogElement | null>(null);
const cancelButton = ref<HTMLButtonElement | null>(null);
const approvedPermanentDeletion = ref(false);
const deleting = computed(() => props.manualRemoval === 'delete-directory');
const composerEffects = computed(() => composerCommandEffects(
  props.previousBindings ?? {}, props.plan?.phpCommands?.bindings, props.runtimeLabels ?? {}, `PHP ${props.runtime.version}`,
));
const planMatches = computed(() => Boolean(props.plan && props.plan.phpFiles.manualRemoval === props.manualRemoval));
const canConfirm = computed(() => planMatches.value && !props.busy && !props.loading && !props.stale
  && (props.cleanup || props.action === 'migrate' || (Array.isArray(props.plan?.phpFiles.processes)
    && (!deleting.value || approvedPermanentDeletion.value)
    && (props.manualRemoval !== 'unregister' || props.plan.phpFiles.processes.length === 0))));

onMounted(() => dialog.value?.showModal());
watch(() => [props.plan, props.manualRemoval, props.stale], () => { approvedPermanentDeletion.value = false; });
watch(() => props.manualRemoval, () => cancelButton.value?.focus(), { flush: 'post' });

function confirm() {
  if (props.plan && canConfirm.value) emit('confirm', props.plan.planId, approvedPermanentDeletion.value);
}

function keepTabFocus(event: KeyboardEvent) {
  if (event.key !== 'Tab' || !props.manualRemoval || !dialog.value) return;
  const buttons = [...dialog.value.querySelectorAll<HTMLElement>('button:enabled, input[type="radio"]:checked:enabled, input[type="checkbox"]:enabled')];
  const current = buttons.indexOf(document.activeElement as HTMLElement);
  if (current < 0 || (event.shiftKey ? current === 0 : current === buttons.length - 1)) {
    event.preventDefault();
    (event.shiftKey ? buttons.at(-1) : buttons[0])?.focus();
  }
}
</script>

<template>
  <dialog ref="dialog" class="confirm-dialog runtime-confirm php-files-confirm" :class="{ 'manual-php-files': manualRemoval }"
    aria-labelledby="php-files-title" aria-describedby="php-files-copy" @cancel.prevent="!busy && emit('cancel')" @keydown="keepTabFocus">
    <h2 id="php-files-title">{{ cleanup && manualRemoval ? '清理 PHP 文件' : deleting ? '永久删除外部 PHP' : manualRemoval
      ? '卸载手动登记的 PHP' : (action === 'migrate' ? '迁移' : '卸载') + '托管 PHP' }} {{ runtime.version }}{{ cleanup && manualRemoval ? '' : '？' }}</h2>
    <div class="php-files-body">
      <fieldset v-if="manualRemoval && !cleanup" class="php-removal-options" :disabled="busy || loading" aria-label="卸载方式">
        <label><input type="radio" name="php-manual-removal" value="unregister" :checked="manualRemoval === 'unregister'"
          @change="emit('selectRemoval', 'unregister')" /> 仅移除登记与 MEnv 关联（默认）</label>
        <label><input type="radio" name="php-manual-removal" value="delete-directory" :checked="deleting"
          @change="emit('selectRemoval', 'delete-directory')" /> 永久删除外部 PHP 专用目录</label>
      </fieldset>
      <div id="php-files-copy" class="dialog-copy">
        <p v-if="loading" role="status">正在生成计划…</p>
        <p v-else-if="cleanup">
          {{ action === 'migrate' ? '新目录已生效。文件清理未完成。' : manualRemoval === 'unregister'
            ? '登记已移除，外部目录和进程会保留。MEnv 关联文件清理未完成。' : '该版本已从列表移除。文件清理未完成。' }}请解除文件占用或检查目录权限后重试。
        </p>
        <template v-else-if="manualRemoval && plan && planMatches">
          <p v-if="plan.phpCommands?.previousDefaultId === runtime.id" class="php-files-warning">将移除 MEnv 的默认 php 映射。移除后可手动设置新的默认版本。</p>
          <p v-if="plan.phpCommands">将移除 MEnv 的 {{ plan.phpCommands.command }} 映射。</p>
          <p v-if="!deleting">外部目录、原 php.ini、进程及运行中的网站会保留。后续扫描可能再次发现该版本。</p>
          <template v-else-if="plan.phpFiles.processes">
            <p v-if="error && plan.phpFiles.processes.length" class="php-files-warning">已停止的进程不会自动重启。</p>
            <template v-else-if="!stale">
              <p v-if="plan.phpFiles.processes.length">将强制停止以下 {{ plan.phpFiles.processes.length }} 个进程。正在执行的任务会中断。</p>
              <p v-else>未发现本版本运行中的 PHP 进程。</p>
            </template>
            <ul v-if="plan.phpFiles.processes.length">
              <li v-for="process in plan.phpFiles.processes" :key="process.pid">
                <template v-if="sitesByPid?.has(process.pid)">网站 {{ sitesByPid.get(process.pid)?.name }} · {{ sitesByPid.get(process.pid)?.endpoint }}<br /></template>
                {{ process.executable }}（PID {{ process.pid }}）
              </li>
            </ul>
          </template>
        </template>
        <template v-else-if="action === 'migrate' && plan">
          <p>迁移将保留启用状态。版本目录内的 php.ini 随目录迁移。校验新目录并完成切换后，MEnv 会清理原目录。</p>
          <p v-if="plan.phpCommands">
            {{ plan.phpCommands.command }}<template v-if="plan.phpCommands.previousDefaultId === runtime.id"> 和默认 php</template> 将指向新目录。
          </p>
          <p>迁移前须停止使用该 PHP 的本地网站。其他已启动的 PHP 进程继续运行。</p>
        </template>
        <template v-else-if="!manualRemoval && plan">
          <p v-if="plan.phpCommands?.previousDefaultId === runtime.id" class="php-files-warning">
            将移除 MEnv 的默认 php 映射。卸载后可手动设置新的默认版本。
          </p>
          <p>将永久删除该托管 PHP 的版本目录及其中的文件。</p>
          <p v-if="plan.phpCommands">将移除 MEnv 的 {{ plan.phpCommands.command }} 映射。</p>
          <template v-if="plan.phpFiles.processes">
            <template v-if="plan.phpFiles.processes.length">
              <p v-if="error" class="php-files-warning">下列进程可能已经退出。已停止的进程不会自动重启。</p>
              <template v-else>
                <p class="php-files-warning">确认后将强制停止从此托管目录启动的 PHP 进程，正在执行的任务会中断。</p>
                <p>发现 {{ plan.phpFiles.processes.length }} 个运行中的 PHP 进程</p>
              </template>
              <ul>
                <li v-for="process in plan.phpFiles.processes" :key="process.pid">
                  <template v-if="sitesByPid?.has(process.pid)">网站 {{ sitesByPid.get(process.pid)?.name }} · {{ sitesByPid.get(process.pid)?.endpoint }}<br /></template>
                  {{ process.executable }}（PID {{ process.pid }}）
                </li>
              </ul>
            </template>
            <p v-else-if="!stale">未发现本版本运行中的 PHP 进程。</p>
          </template>
          <p v-else role="alert">此卸载计划未提供进程清单。请关闭弹窗并重新生成计划。</p>
        </template>
      </div>
      <div v-if="!cleanup && plan && planMatches" class="dialog-copy">
        <p v-for="effect in composerEffects" :key="effect">{{ effect }}</p>
        <p v-if="!plan.phpFiles.backupPaths.length">历史备份会保留。</p>
        <p>网站目录和文件会保留。<template v-if="savedSites?.length">{{ action === 'migrate' ? '已保存网站的 PHP 绑定将同步到迁移后的目录。' : '关联的已保存网站配置会保留，PHP 绑定将失效。可在网站管理中重新选择 PHP。' }}</template></p>
        <template v-if="savedSites?.length">
          <p>关联的已保存网站（{{ savedSites.length }}），含已停止的网站：</p>
          <ul><li v-for="site in savedSites" :key="site.id">{{ site.name }} · http://127.0.0.1:{{ site.port }}<br /><code class="confirm-path">{{ site.docroot }}</code></li></ul>
        </template>
        <template v-if="manualRemoval === 'unregister' && preservedServers?.length">
          <p>以下网站进程会继续运行，可在网站管理中单独停止：</p>
          <ul><li v-for="site in preservedServers" :key="site.serverId">{{ site.name }} · {{ site.endpoint }}<template v-if="site.pid">（PID {{ site.pid }}）</template></li></ul>
        </template>
      </div>
      <div v-if="plan && planMatches" class="dialog-plan">
        <div v-if="!cleanup || manualRemoval !== 'unregister'"><span>{{ action === 'migrate' ? '原目录' : manualRemoval ? '外部目录' : '版本目录' }}</span><strong class="confirm-path">{{ plan.phpFiles.installDirectory }}</strong></div>
        <div v-if="plan.phpFiles.destinationDirectory"><span>目标目录</span><strong class="confirm-path">{{ plan.phpFiles.destinationDirectory }}</strong></div>
        <div v-if="plan.phpFiles.iniPath"><span>{{ cleanup ? '待清理的 php.ini' : action === 'migrate' ? '随目录迁移的 php.ini' : '随目录删除的 php.ini' }}</span><strong class="confirm-path">{{ plan.phpFiles.iniPath }}</strong></div>
        <div v-for="path in plan.phpFiles.backupPaths" :key="path"><span>旧计划待清理的备份</span><strong class="confirm-path">{{ path }}</strong></div>
        <div v-if="plan.phpFiles.journalPath"><span>安装记录</span><strong class="confirm-path">{{ plan.phpFiles.journalPath }}</strong></div>
      </div>
      <div v-if="deleting && planMatches && plan?.phpFiles.processes && !cleanup && !stale" class="dialog-copy php-removal-approval">
        <p>将永久删除上述已登记专用目录及全部内容。此操作无法撤销。</p>
        <label><input v-model="approvedPermanentDeletion" type="checkbox" :disabled="busy || loading" /> 我确认永久删除上述外部目录</label>
      </div>
      <p v-if="error" class="inline-alert confirm-path" role="alert">{{ error }}</p>
    </div>
    <div class="dialog-actions">
      <button ref="cancelButton" type="button" class="button secondary" autofocus :disabled="busy" @click="emit('cancel')">{{ cleanup ? '关闭' : '取消' }}</button>
      <button v-if="manualRemoval && !cleanup && !busy && !loading && (stale || error && !planMatches)"
        type="button" class="button primary" @click="emit('refresh')">刷新计划</button>
      <button v-else type="button" class="button"
        :class="action === 'uninstall' && !cleanup && manualRemoval !== 'unregister' ? 'danger' : 'primary'"
        :disabled="!canConfirm"
        @keydown.enter="deleting && !cleanup && $event.preventDefault()" @click="confirm">
        {{ cleanup ? (busy ? '正在清理…' : '重试清理') : action === 'migrate' ? (busy ? '正在迁移…' : '确认迁移')
          : manualRemoval ? (busy ? '处理中…' : deleting ? '永久删除并卸载' : '确认移除') : (busy ? '正在卸载…' : '确认卸载') }}
      </button>
    </div>
  </dialog>
</template>
