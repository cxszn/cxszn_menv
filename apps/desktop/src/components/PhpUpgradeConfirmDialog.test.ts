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

  it('previews Composer following the target on upgrade and rollback', async () => {
    for (const artifactId of ['php-8.3.38-nts-x64', null]) {
      const dialog = await render({
        previousBindings: { composer: runtime.id, composer83: runtime.id },
        plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, artifactId }, phpCommands: {
          ...plan.phpCommands!, bindings: { composer: 'target', composer83: 'target' },
        } },
      });
      expect(dialog).toContain('composer、composer83 将指向 PHP 8.3.38');
    }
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

  it.each([
    [plan.phpUpgrade.artifactId, false, '升级'],
    [plan.phpUpgrade.artifactId, true, '切换'],
    [null, true, '回退'],
  ])('blocks confirmation without disabling cancellation (%s, %s, %s)', async (artifactId, targetExists, verb) => {
    const dialog = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, artifactId, targetExists, extensionMigrations: [
      { dllName: 'php_imagick.dll', artifactId: null, enabled: true, action: 'block', reason: '目标版本缺少匹配构建' },
    ] } } });
    expect(dialog).toContain('php_imagick.dll');
    expect(dialog).toContain('目标版本缺少匹配构建');
    expect(dialog).toContain('重新生成计划');
    expect(dialog).toMatch(/role="alert"[^>]*>[^<]*1 项扩展阻止/);
    expect(dialog).toMatch(new RegExp(`disabled[^>]*>\\s*确认${verb}`));
    expect(dialog).toMatch(/<button(?=[^>]*secondary)(?![^>]*disabled)[^>]*>取消/);
  });

  it('shows each planned disposition, signed build, and enabled state', async () => {
    const dialog = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, extensionMigrations: [
      { dllName: 'php_redis.dll', artifactId: 'redis-6.1', enabled: true, action: 'migrate', reason: '清单有匹配构建' },
      { dllName: 'php_custom.dll', artifactId: null, enabled: false, action: 'keep-source', reason: '非托管文件' },
    ] } } });
    expect(dialog).toContain('第三方扩展兼容性与迁移计划');
    expect(dialog).toContain('按签名清单重装');
    expect(dialog).toContain('仅保留在源版本');
    expect(dialog.indexOf('php_custom.dll')).toBeLessThan(dialog.indexOf('php_redis.dll'));
    expect(dialog).toContain('redis-6.1');
    expect(dialog).toContain('源配置已启用');
    expect(dialog).toContain('源配置未启用');
    expect(dialog).toContain('非托管文件');
    expect(dialog).toMatch(/<button(?=[^>]*primary)(?![^>]*disabled)[^>]*>确认升级/);

    const switching = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, targetExists: true, extensionMigrations: [
      { dllName: 'php_xdebug.dll', artifactId: 'xdebug-3.5', enabled: true, action: 'reuse-target', reason: '目标已有签名构建' },
    ] } } });
    expect(switching).toContain('复用目标扩展');
    expect(switching).toContain('目标已有签名构建');
    expect(switching).toContain('目标配置已启用');
    expect(switching).toMatch(/<button(?=[^>]*primary)(?![^>]*disabled)[^>]*>确认切换/);
  });

  it('accepts omitted empty migration lists without hiding unassessed external modules', async () => {
    expect(await render()).toContain('未列出需要处理的第三方扩展');
    const old = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, externalExtensions: ['redis'] } } });
    expect(old).toContain('此计划未提供第三方扩展兼容性结果');
    const empty = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, extensionMigrations: [] } } });
    expect(empty).toContain('此计划没有第三方扩展需要处理');
    expect(empty).not.toContain('此计划未提供第三方扩展兼容性结果');
  });

  it('explains mixed Imagick files only for a planned reinstallation', async () => {
    const extensionMigrations = [{ dllName: 'php_imagick.dll', artifactId: 'imagick-3.8.1', enabled: true,
      action: 'migrate' as const, reason: '27 个核心 DLL，143 个文件。' }];
    const html = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, extensionMigrations } } });
    expect(html).toContain('27 个核心 DLL');
    expect(html).toContain('143 个文件');
    expect(html).toContain('php.exe 同目录');
    expect(html).toContain('ext\\menv-imagick');
    expect(html).toContain('用户级 PATH 保持不变');
    expect(html).toContain('任何同名文件');
    const reused = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade, targetExists: true,
      extensionMigrations: extensionMigrations.map((item) => ({ ...item, action: 'reuse-target' as const, reason: '沿用目标已有扩展。' })) } } });
    expect(reused).not.toContain('27 个核心 DLL');
  });

  it('explains MEnv startup requirements when Imagick migrates into a non-ASCII directory', async () => {
    const html = await render({ plan: { ...plan, phpUpgrade: { ...plan.phpUpgrade,
      targetExecutable: 'D:\\开发环境\\php\\8.3.38\\php.exe', extensionMigrations: [
        { dllName: 'php_imagick.dll', artifactId: 'imagick-3.8.1', enabled: true, action: 'migrate', reason: '匹配的受管构建' },
      ],
    } } });
    expect(html).toContain('MENV_IMAGICK_DIR');
    expect(html).toContain('新版 MEnv 命令');
    expect(html).toContain('网站启动');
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
