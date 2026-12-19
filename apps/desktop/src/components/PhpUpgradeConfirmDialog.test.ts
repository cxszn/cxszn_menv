import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { describe, expect, it } from 'vitest';
import PhpUpgradeConfirmDialog from './PhpUpgradeConfirmDialog.vue';
import type { PhpUpgradePlan, RuntimeRecord } from '../types/runtime';

const runtime = { id: 'source', version: '8.3.14', architecture: 'x64', ts: 'nts', activation: 'active' } as RuntimeRecord;
const plan: PhpUpgradePlan = {
  planId: 'upgrade',
  phpUpgrade: {
    artifactId: 'php-8.3.38-nts-x64', sourceVersion: runtime.version, targetVersion: '8.3.38',
    targetExecutable: 'C:\\MEnv\\env\\php\\8.3.38\\php.exe', targetExists: false,
    configSource: 'C:\\MEnv\\config\\source\\php.ini', configIdentity: 'planned-config',
    extensions: ['curl'], externalExtensions: [],
  },
  phpCommands: { command: 'php83', previousDefaultId: runtime.id, defaultId: 'target' },
};

const render = (overrides = {}) => renderToString(createSSRApp(PhpUpgradeConfirmDialog, { runtime, plan, busy: false, error: '', ...overrides }));

describe('PHP upgrade confirmation', () => {
  it('shows the planned executable, configuration, extension and command effects', async () => {
    const dialog = await render();
    expect(dialog).toContain('8.3.14 → 8.3.38');
    expect(dialog).toContain(plan.phpUpgrade.targetExecutable);
    expect(dialog).toContain(plan.phpUpgrade.configSource);
    expect(dialog).toContain('C:\\MEnv\\env\\php\\8.3.38\\php.ini');
    expect(dialog).toContain('curl');
    expect(dialog).toContain('默认 php 将切换');
    expect(dialog).toContain('运行中的 PHP 进程不会停止');
    expect(dialog).toContain('保留当前版本用于回退');
    expect(dialog).toMatch(/<input(?=[^>]*type="checkbox")(?=[^>]*checked)[^>]*>/);
  });

  it('uses the installed configuration on rollback and disables failed confirmation', async () => {
    const dialog = await render({
      plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, artifactId: null, targetExists: true } },
      error: '外部 DLL 与目标构型不兼容',
    });
    expect(dialog).toContain('使用目标版本已有的配置');
    expect(dialog).toContain('无须下载');
    expect(dialog).toContain('外部 DLL 与目标构型不兼容');
    expect(dialog).not.toContain('保留当前版本用于回退');
    expect(dialog).toMatch(/disabled[^>]*>\s*确认回退/);
  });

  it('offers separate cleanup after switching to an installed target', async () => {
    const dialog = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, targetExists: true } } });
    expect(dialog).toContain('确认切换');
    expect(dialog).not.toContain('两个版本均保留');
    expect(dialog).toContain('保留当前版本用于回退');
  });

  it('identifies websites that keep using the source PHP after switching versions', async () => {
    const dialog = await render({ sites: [
      { id: 'one', name: '商店', docroot: 'C:\\Sites\\Shop', port: 8000 },
      { id: 'two', name: '已停止接口', docroot: 'C:\\Sites\\API', port: 8001 },
    ] });
    expect(dialog).toContain('以下网站继续使用 PHP 8.3.14');
    expect(dialog).toContain('商店');
    expect(dialog).toContain('http://127.0.0.1:8001');
    expect(dialog).toContain('已停止接口');
    expect(dialog).toContain('网站绑定不会自动切换');
  });
});
