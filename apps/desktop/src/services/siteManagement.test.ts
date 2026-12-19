import { describe, expect, it, vi } from 'vitest';
import type { PhpSiteDraft, PhpSitePlan } from '../types/runtime';
import { usePhpSiteWrite } from './siteManagement';

const draft: PhpSiteDraft = { id: null, runtimeId: 'php', name: '商城', docroot: 'D:\\shop', port: 8000, allowDuplicate: false };
const plan: PhpSitePlan = {
  planId: 'plan', serverId: null, site: {
    ...draft, id: 'site', executablePath: 'D:\\php\\php.exe', version: '8.3.38', createdAt: '', updatedAt: '', bindingRemoved: false,
  },
};

function setup() {
  const service = { planPhpSite: vi.fn().mockResolvedValue(plan), applyPhpSite: vi.fn().mockResolvedValue(undefined), cancelPhpSite: vi.fn() };
  const write = usePhpSiteWrite(service, String);
  return { service, write };
}

describe('website write confirmation', () => {
  it('applies only an explicitly confirmed plan and returns its bound site', async () => {
    const { service, write } = setup();
    await write.prepare(draft, null, 'start');
    expect(service.planPhpSite).toHaveBeenCalledWith(draft, null);
    expect(service.applyPhpSite).not.toHaveBeenCalled();
    expect(await write.confirm()).toEqual({ plan, action: 'start' });
    expect(service.applyPhpSite).toHaveBeenCalledWith(plan.planId);
    expect(write.pending.value).toBeNull();
  });

  it('retains a failed removal plan for recovery and cancels without another apply', async () => {
    const { service, write } = setup();
    await write.prepare(null, plan.site.id, 'remove');
    service.applyPhpSite.mockRejectedValueOnce(new Error('无法停止网站'));
    expect(await write.confirm()).toBeNull();
    expect(write.pending.value?.action).toBe('remove');
    expect(write.applyError.value).toContain('无法停止网站');
    write.cancel();
    expect(service.cancelPhpSite).toHaveBeenCalledWith(plan.planId);
    expect(service.applyPhpSite).toHaveBeenCalledTimes(1);
  });
});
