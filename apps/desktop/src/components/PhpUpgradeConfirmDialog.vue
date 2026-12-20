<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import type { PhpSite, PhpUpgradePlan, RuntimeRecord } from '../types/runtime';
import { composerCommandEffects } from '../services/environmentPresentation';
import { supportsBundledComposer } from '../services/phpVersions';

const props = defineProps<{
  runtime: RuntimeRecord;
  plan: PhpUpgradePlan;
  busy: boolean;
  error: string;
  previousBindings?: Record<string, string>;
  runtimeLabels?: Record<string, string>;
  retained?: boolean;
  sites?: Pick<PhpSite, 'id' | 'name' | 'docroot' | 'port'>[];
}>();

const emit = defineEmits<{ cancel: []; confirm: [keepSource: boolean] }>();
const dialog = ref<HTMLDialogElement | null>(null);
const keepSource = ref(true);
const rollback = computed(() => props.plan.phpUpgrade.artifactId === null);
const migrationDisposition = {
  block: { order: 0, label: '阻止操作' },
  'keep-source': { order: 1, label: '仅保留在源版本' },
  migrate: { order: 2, label: '按签名清单重装' },
  'reuse-target': { order: 3, label: '复用目标扩展' },
};
const migrations = computed(() => props.plan.phpUpgrade.extensionMigrations?.slice().sort(
  (left, right) => migrationDisposition[left.action].order - migrationDisposition[right.action].order,
));
const blockerCount = computed(() => migrations.value?.filter(({ action }) => action === 'block').length ?? 0);
const canConfirm = computed(() => !props.busy && !props.error && blockerCount.value === 0);
const composerEffects = computed(() => composerCommandEffects(
  props.previousBindings ?? {}, props.plan.phpCommands?.bindings, props.runtimeLabels ?? {}, `PHP ${props.plan.phpUpgrade.targetVersion}`,
));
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
      <p v-for="effect in composerEffects" :key="effect">{{ effect }}</p>
      <p v-if="plan.phpCommands && !supportsBundledComposer(plan.phpUpgrade.targetVersion)">Composer 2.11.4 要求 PHP ≥ 7.2.5，目标版本不提供 Composer 命令。</p>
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
    <section class="dialog-copy extension-migrations" aria-labelledby="php-extension-migrations-title">
      <h3 id="php-extension-migrations-title">第三方扩展兼容性与迁移计划</h3>
      <template v-if="migrations === undefined && plan.phpUpgrade.externalExtensions.length">
        <p class="catalog-warning">此计划未提供第三方扩展兼容性结果。</p>
        <p>第三方 DLL 不会复制。外部扩展路径或扩展加载失败会阻止{{ verb }}。</p>
      </template>
      <p v-else-if="migrations === undefined">本次计划未列出需要处理的第三方扩展。</p>
      <p v-else-if="!migrations.length">此计划没有第三方扩展需要处理。</p>
      <ul v-else class="extension-migration-list">
        <li v-for="migration in migrations" :key="migration.dllName">
          <p class="extension-migration-summary">
            <strong>{{ migration.dllName }}</strong>
            <span :class="{ 'catalog-danger': migration.action === 'block', 'catalog-warning': migration.action === 'keep-source' }">{{ migrationDisposition[migration.action].label }}</span>
            <span>{{ plan.phpUpgrade.targetExists ? '目标' : '源' }}配置{{ migration.enabled ? '已启用' : '未启用' }}</span>
          </p>
          <p v-if="migration.artifactId">构建 <code>{{ migration.artifactId }}</code></p>
          <p>{{ migration.reason }}</p>
          <p v-if="migration.dllName === 'php_imagick.dll' && migration.action === 'migrate'">Imagick 核心运行库 CORE_RL_*.dll 将放在目标 php.exe 同目录，主 DLL、格式模块及许可证放在 ext\menv-imagick。任何同名文件冲突均中止，外部原件不接管，用户级 PATH 保持不变。若已有 PHP 版本命令，请先在环境管理更新命令后再用。<template v-if="/[^\x00-\x7f]/.test(plan.phpUpgrade.targetExecutable)">中文等非 ASCII 路径使用 MENV_IMAGICK_DIR 展开，需通过新版 MEnv 命令或 MEnv 网站启动入口运行。</template></p>
          <p v-if="migration.action === 'keep-source'">需要在目标版本使用此扩展时，请向供应商获取兼容构建。</p>
        </li>
      </ul>
    </section>
    <div v-if="!rollback" class="upgrade-retention">
      <label><input v-model="keepSource" type="checkbox" :disabled="!canConfirm || retained" /> 保留当前版本用于回退</label>
      <small v-if="retained">已手动保留。</small>
      <small v-else-if="!keepSource">{{ verb }}成功后将打开卸载确认，你仍可取消卸载。</small>
    </div>
    <div v-if="error" class="catalog-error" role="alert"><span aria-hidden="true">!</span><span>{{ error }} 请关闭并重新生成计划。</span></div>
    <p v-if="blockerCount" class="dialog-copy catalog-danger" role="alert">{{ blockerCount }} 项扩展阻止{{ verb }}。请取消，处理上述问题后重新生成计划。</p>
    <div class="dialog-actions">
      <button type="button" class="button secondary" autofocus :disabled="busy" @click="emit('cancel')">{{ error ? '关闭' : '取消' }}</button>
      <button type="button" class="button primary" :disabled="!canConfirm" @click="canConfirm && emit('confirm', retained || keepSource)">
        {{ busy ? `正在${verb}…` : `确认${verb}` }}
      </button>
    </div>
  </dialog>
</template>

<style scoped>
.extension-migrations { overflow-wrap: anywhere; }
.extension-migrations h3 { margin-bottom: 0.4rem; color: var(--text); font-size: 0.8rem; }
.extension-migration-list { margin: 0; padding: 0; list-style: none; }
.extension-migration-list li { padding: 0.5rem 0; border-top: 1px solid var(--border-light); }
.extension-migration-list p { margin-bottom: 0.15rem; }
.extension-migration-summary { display: flex; flex-wrap: wrap; column-gap: 0.55rem; }
.extension-migration-summary strong { color: var(--text); }
</style>
