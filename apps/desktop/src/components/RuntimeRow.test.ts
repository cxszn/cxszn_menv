import { describe, expect, it } from 'vitest';
import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { createMockRuntimeService } from '../services/mockRuntimeService';
import RuntimeRow from './RuntimeRow.vue';

describe('PHP runtime row', () => {
  it('shows saved and running site counts and delegates creation to website management', async () => {
    const { runtimes: [runtime] } = await createMockRuntimeService().getSnapshot();
    const html = await renderToString(createSSRApp(RuntimeRow, {
      runtime, selected: false, siteCount: 3, runningSiteCount: 1,
    }));
    expect(html).toContain('关联网站 3');
    expect(html).toContain('运行中 1');
    expect(html).not.toContain('添加本地网站');
    const empty = await renderToString(createSSRApp(RuntimeRow, {
      runtime, selected: false, siteCount: 0, runningSiteCount: 0,
    }));
    expect(empty).not.toContain('关联网站');
  });
  it('shows actual version commands and the default independently, and offers a legacy update', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const runtime = runtimes[0]!;
    const render = (command?: string) => renderToString(createSSRApp(RuntimeRow, {
      runtime, command, isDefault: true, selected: false,
    }));
    const composer = await renderToString(createSSRApp(RuntimeRow, {
      runtime, command: 'php83', composerCommands: ['composer', 'composer83'], isDefault: true, selected: false,
    }));
    expect(composer).toContain('composer · composer83');
    const current = await render('php83');
    expect(current).toContain('已启用 · php83');
    expect(current).toContain('默认 php');
    expect(current).toContain('禁用');
    expect(current).toContain('更新命令');
    expect(current).toContain('扩展');
    expect(current).toContain('php.ini');
    expect(current).toContain(runtime.path);
    const legacy = await render();
    expect(legacy).not.toContain('已启用 · php83');
    expect(legacy).toContain('更新命令');
    expect(legacy).toContain('Composer 待更新命令');
    const unsupported = await renderToString(createSSRApp(RuntimeRow, {
      runtime: { ...runtime, version: '7.2.4' }, selected: false,
    }));
    expect(unsupported).toContain('Composer 不支持此 PHP');
  });

  it('lets an enabled manual PHP installation update its command without dropping disable or default', async () => {
    const { runtimes: [fixture] } = await createMockRuntimeService().getSnapshot();
    const runtime = { ...fixture!, source: 'manual', availability: 'manual', path: 'D:\\php\\php.exe' } as const;
    const html = await renderToString(createSSRApp(RuntimeRow, { runtime, command: 'php83', selected: false }));
    expect(html).toContain('更新命令');
    expect(html).toContain('禁用');
    expect(html).toContain('设为默认 php');
  });

  it('keeps non-PHP runtimes read-only', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const runtime = runtimes.find(({ family }) => family === 'python')!;
    const row = await renderToString(createSSRApp(RuntimeRow, { runtime, selected: false }));
    expect(row).toContain('仅检测');
    expect(row).not.toContain('php.ini');
    expect(row).not.toContain('设为默认 php');
    expect(row).not.toContain('添加本地网站');
  });

  it('links saved websites for each PHP ownership without a creation entry', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const broken = { ...runtimes[0]!, health: 'error' as const };
    expect(await renderToString(createSSRApp(RuntimeRow, { runtime: broken, selected: false })))
      .not.toContain('添加本地网站');
    for (const availability of ['managed', 'manual', 'detected-unmanaged'] as const) {
      const runtime = { ...runtimes[0]!, availability, source: availability };
      const row = await renderToString(createSSRApp(RuntimeRow, { runtime, selected: false, siteCount: 2 }));
      expect(row).not.toContain('添加本地网站');
      expect(row).toContain('查看 PHP ' + runtime.version + ' 的 2 个关联网站');
    }
    const unavailable = { ...runtimes[0]!, availability: 'invalid-path' };
    expect(await renderToString(createSSRApp(RuntimeRow, { runtime: unavailable, selected: false })))
      .not.toContain('添加本地网站');
  });

  it('exposes upgrade, history and retained rollback actions on a managed group', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const runtime = runtimes[0]!;
    const row = await renderToString(createSSRApp(RuntimeRow, {
      runtime, selected: false, retained: true, historyCount: 2, rollbackVersion: '8.3.13',
      upgradeVersion: '8.3.38', upgradeInstalled: true,
    }));
    expect(row).toContain('直接切换');
    expect(row).toContain('8.3.38');
    expect(row).toContain('历史版本');
    expect(row).toContain('name="php-runtime-actions"');
    expect(row).toContain('回退到 8.3.13');
    expect(row).toContain('取消保留');
    expect(row).not.toContain('aria-label="卸载 PHP');
  });

  it('shows migration only for the old layout and uninstall for managed or registered PHP', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const target = runtimes[0]!;
    const render = (overrides = {}) => renderToString(createSSRApp(RuntimeRow, {
      runtime: { ...target, path: 'C:\\Data\\cxszn-menv\\versions\\php\\8.3.14\\x86_64\\php.exe', ...overrides },
      selected: false,
    }));

    expect(await render()).toContain('迁移到客户端目录');
    expect(await render()).toContain('aria-label="卸载 PHP 8.3.14"');
    const current = await render({ path: 'R:\\MEnv\\env\\php\\8.3.14\\php.exe' });
    expect(current).not.toContain('迁移到客户端目录');
    expect(current).toContain('aria-label="卸载 PHP 8.3.14"');
    const manual = await render({ path: 'R:\\App\\Env\\php\\php8.5.11\\php.exe', source: 'manual', availability: 'manual' });
    expect(manual).toContain('aria-label="卸载 PHP 8.3.14"');
    expect(manual).not.toContain('迁移到客户端目录');
    for (const ownership of [{ source: 'manual' }, { availability: 'manual' }, { family: 'node' }, { source: 'detected-unmanaged', availability: 'detected-unmanaged' }]) {
      const external = await render(ownership);
      expect(external).not.toContain('迁移到客户端目录');
      expect(external).not.toContain('卸载');
    }
  });
});
