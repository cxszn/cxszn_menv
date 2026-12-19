import { ref, shallowRef } from 'vue';
import type { PhpSiteDraft, PhpSitePlan, RuntimeRecord, RuntimeService } from '../types/runtime';
import { TauriRuntimeError } from './tauriRuntimeService';

export type PhpSiteWriteAction = 'save' | 'start' | 'restart' | 'remove';
type PendingWrite = { plan: PhpSitePlan; action: PhpSiteWriteAction };

export function availablePhpInstallations(runtimes: RuntimeRecord[]) {
  return runtimes.filter((runtime) => runtime.family === 'php' && runtime.path
    && ['managed', 'manual', 'detected-unmanaged'].includes(runtime.availability) && runtime.health !== 'error');
}

export function phpInstallationLabel(runtime: RuntimeRecord) {
  return `PHP ${runtime.version}${runtime.ts ? ` ${runtime.ts.toUpperCase()}` : ''}`;
}

export function usePhpSiteWrite(
  service: Pick<RuntimeService, 'planPhpSite' | 'applyPhpSite' | 'cancelPhpSite'>,
  describeError: (error: unknown, fallback: string) => string,
) {
  const pending = shallowRef<PendingWrite | null>(null);
  const busy = ref(false);
  const planError = shallowRef<{ message: string; code?: string } | null>(null);
  const applyError = ref('');
  let disposed = false;

  async function prepare(draft: PhpSiteDraft | null, siteId: string | null, action: PhpSiteWriteAction) {
    if (busy.value || pending.value || disposed) return;
    busy.value = true;
    planError.value = null;
    try {
      const plan = await service.planPhpSite(draft, siteId);
      if (disposed) service.cancelPhpSite(plan.planId);
      else pending.value = { plan, action };
    } catch (cause) {
      if (!disposed) planError.value = {
        message: describeError(cause, '无法生成网站配置计划'),
        ...(cause instanceof TauriRuntimeError ? { code: cause.code } : {}),
      };
    } finally {
      busy.value = false;
    }
  }

  async function confirm() {
    const request = pending.value;
    if (!request || busy.value || disposed) return null;
    busy.value = true;
    applyError.value = '';
    try {
      await service.applyPhpSite(request.plan.planId);
      pending.value = null;
      return request;
    } catch (cause) {
      applyError.value = describeError(cause, request.action === 'remove' ? '无法移除网站配置' : '无法保存网站配置');
      return null;
    } finally {
      busy.value = false;
    }
  }

  function cancel() {
    if (busy.value || !pending.value) return;
    service.cancelPhpSite(pending.value.plan.planId);
    pending.value = null;
    applyError.value = '';
  }

  function dispose() {
    disposed = true;
    cancel();
  }

  return { pending, busy, planError, applyError, prepare, confirm, cancel, dispose };
}
