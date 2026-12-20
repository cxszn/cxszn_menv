import { reactive } from 'vue';
import { getPhpIniExtensions, type PhpIniExtension } from '../services/phpIni';
import { TauriRuntimeError } from '../services/tauriRuntimeService';
import type {
  PhpExtensionAction, PhpExtensionOption, PhpExtensionPlan, PhpExtensionReport,
  PhpIniProject, PhpIniResult, RuntimeRecord, RuntimeService,
} from '../types/runtime';

export interface PhpExtensionRow extends PhpIniExtension {
  origin: 'built-in' | 'bundled' | 'third-party' | 'local';
  declaration: 'enabled' | 'disabled' | 'enable' | 'disable';
  state: 'loaded' | 'not-enabled' | 'load-failed' | 'not-installed' | 'unchecked';
  option: PhpExtensionOption | undefined;
  version: string | undefined;
  canInstall: boolean;
  canUpgrade: boolean;
  canUninstall: boolean;
}

const moduleName = (name: string) => name.toLowerCase().replace(/^zend\s+/, '').replace(/ /g, '_');

export function phpExtensionRows(
  draft: string, baseline: string, source: Pick<PhpIniResult, 'extensions' | 'extensionDir'>,
  report: PhpExtensionReport | null,
): PhpExtensionRow[] {
  const managedDlls = report?.options.some(({ name, installed, installedArtifactId }) => name === 'imagick' && installed && installedArtifactId)
    ? [source.extensionDir + '\\menv-imagick\\php_imagick.dll'] : [];
  const entries = new Map(getPhpIniExtensions(draft, source.extensions, source.extensionDir, managedDlls).map((item) => [item.name, item]));
  const saved = new Map(getPhpIniExtensions(baseline, source.extensions, source.extensionDir, managedDlls).map((item) => [item.name, item.active > 0]));
  const builtIn = new Map(Object.entries(report?.builtIn ?? {}).map(([name, version]) => [moduleName(name), version]));
  const loaded = new Map(Object.entries(report?.loaded ?? {}).map(([name, version]) => [moduleName(name), version]));
  const options = new Map((report?.options ?? []).map((item) => [moduleName(item.name), item]));
  const bundled = new Set((report?.bundled ?? []).map(moduleName));
  for (const [name, option] of options) {
    if (!entries.has(name)) entries.set(name, {
      name, fileName: option.installed && option.installedArtifactId ? option.fileName : null,
      directive: name === 'xdebug' ? 'zend_extension' : 'extension', active: 0,
    });
  }
  for (const name of [...builtIn.keys(), ...loaded.keys()]) {
    if (!entries.has(name)) entries.set(name, { name, fileName: null, directive: 'extension', active: 0 });
  }
  return [...entries.values()].map((item): PhpExtensionRow => {
    const option = options.get(item.name);
    const builtin = builtIn.has(item.name);
    const owned = Boolean(option?.installed && option.installedArtifactId);
    const fileName = item.fileName ?? (owned ? option!.fileName : null);
    const installed = Boolean(fileName);
    const enabled = saved.get(item.name) ?? false;
    const active = item.active > 0;
    return {
      ...item, fileName, origin: builtin ? 'built-in' : option ? 'third-party' : bundled.has(item.name) ? 'bundled' : 'local',
      declaration: active !== enabled ? active ? 'enable' : 'disable' : active ? 'enabled' : 'disabled',
      state: builtin || loaded.has(item.name) ? 'loaded'
        : enabled && report?.loaded != null ? 'load-failed'
          : !installed ? 'not-installed' : report?.loaded == null ? 'unchecked' : 'not-enabled',
      version: builtIn.get(item.name) ?? loaded.get(item.name) ?? option?.installed ?? option?.available ?? undefined,
      option,
      canInstall: Boolean(option?.artifactId && option.available && !installed && !(item.name === 'imagick' && active) && !loaded.has(item.name) && !option.reason),
      canUpgrade: Boolean(owned && option?.canUpgrade && option.artifactId),
      canUninstall: owned,
    };
  }).sort((a, b) => a.name.localeCompare(b.name));
}

type ExtensionConfirmation =
  | { kind: 'external'; action: PhpExtensionAction; artifactId: string }
  | { kind: 'plan'; plan: PhpExtensionPlan };

export function createPhpExtensionManager(context: {
  service: RuntimeService;
  runtime: RuntimeRecord;
  project?: PhpIniProject | null | undefined;
  changed: (name: string, action: PhpExtensionAction) => Promise<void>;
}) {
  const state = reactive({
    report: null as PhpExtensionReport | null,
    busy: null as 'read' | 'check' | 'plan' | 'apply' | null,
    pending: null as ExtensionConfirmation | null,
    error: '', status: '', installedName: '',
    async load(checkLoaded = false, resetAfterRead = false) {
      if (state.busy) return;
      state.busy = checkLoaded ? 'check' : 'read';
      state.error = '';
      if (resetAfterRead) {
        state.status = '';
        state.installedName = '';
      }
      if (state.report) {
        state.report.loaded = null;
        state.report.hadStartupDiagnostics = false;
      }
      try {
        state.report = await context.service.listPhpExtensions(context.runtime.id, checkLoaded, context.project ?? undefined);
      } catch (failure) {
        state.error = '扩展检查未完成。' + message(failure);
      } finally {
        state.busy = null;
      }
    },
    async request(action: PhpExtensionAction, artifactId: string) {
      if (state.busy || state.pending) return;
      state.error = '';
      state.status = '';
      if (context.runtime.source === 'detected-unmanaged') {
        state.error = '仅扫描发现的 PHP 需先登记，才能安装、升级或卸载 DLL。';
        return;
      }
      if (context.runtime.source === 'manual') state.pending = { kind: 'external', action, artifactId };
      else await plan(action, artifactId, false);
    },
    async confirm() {
      const current = state.pending;
      if (!current || state.busy) return;
      if (current.kind === 'external') {
        await plan(current.action, current.artifactId, true);
        return;
      }
      state.busy = 'apply';
      state.error = '';
      state.status = '';
      try {
        await context.service.applyPhpExtension(current.plan.planId);
        state.pending = null;
        if (state.report) state.report.loaded = null;
        const { name, action } = current.plan.phpExtension;
        state.installedName = action === 'uninstall' ? '' : name;
        state.status = `${name} ${action === 'uninstall' ? '已卸载' : action === 'upgrade' ? '已升级' : '已安装'}，未修改 php.ini。`
          + (action === 'uninstall' ? '已有声明请单独移除并保存。' : '启用需勾选扩展，再单独确认保存配置。');
        await context.changed(name, action);
      } catch (failure) {
        state.error = (state.pending ? '扩展操作未完成。' : '扩展操作已完成，但列表刷新未完成。') + message(failure);
      } finally {
        state.busy = null;
      }
      if (!state.pending && !state.error) await state.load();
    },
    cancel() {
      if (!state.busy) state.pending = null;
    },
  });

  async function plan(action: PhpExtensionAction, artifactId: string, externalConfirmed: boolean) {
    state.busy = 'plan';
    state.error = '';
    try {
      const result = await context.service.planPhpExtension(context.runtime.id, action, artifactId, externalConfirmed);
      state.pending = { kind: 'plan', plan: result };
    } catch (failure) {
      state.error = '无法生成扩展计划。' + message(failure);
    } finally {
      state.busy = null;
    }
  }

  return state;
}

function message(failure: unknown) {
  if (failure instanceof TauriRuntimeError) return failure.message + '（' + failure.code + '）' + failure.nextActions.join(' ');
  return failure instanceof Error ? failure.message : '请重试。';
}

export type PhpExtensionManager = ReturnType<typeof createPhpExtensionManager>;
