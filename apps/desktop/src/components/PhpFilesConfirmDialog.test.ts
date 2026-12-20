import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { describe, expect, it } from 'vitest';
import { createMockRuntimeService } from '../services/mockRuntimeService';
import PhpFilesConfirmDialog from './PhpFilesConfirmDialog.vue';

describe('PHP file confirmation', () => {
  it('lists all saved bindings including stopped sites and preserves website files on PHP removal', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [runtime] } = await service.getSnapshot();
    const plan = await service.planPhpFiles('uninstall', runtime!.id);
    const html = await renderToString(createSSRApp(PhpFilesConfirmDialog, {
      runtime, plan, action: 'uninstall', savedSites: [
        { id: 'one', name: '已停止网站', docroot: 'C:\\Sites\\stopped', port: 8000 },
        { id: 'two', name: '运行网站', docroot: 'C:\\Sites\\running', port: 8001 },
      ],
    }));
    expect(html).toContain('关联的已保存网站（2）');
    expect(html).toContain('已停止网站');
    expect(html).toContain('网站目录和文件会保留');
    expect(html).toContain('绑定将失效');
  });

  it('shows live website processes retained by registration-only removal', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [runtime] } = await service.getSnapshot();
    const plan = await service.planPhpFiles('uninstall', runtime!.id);
    plan.phpFiles.manualRemoval = 'unregister';
    const html = await renderToString(createSSRApp(PhpFilesConfirmDialog, {
      runtime, plan, action: 'uninstall', manualRemoval: 'unregister', preservedServers: [
        { serverId: 'live', name: '保留进程', endpoint: 'http://127.0.0.1:8000', pid: 991 },
      ],
    }));
    expect(html).toContain('以下网站进程会继续运行');
    expect(html).toContain('保留进程');
    expect(html).toContain('PID 991');
    expect(html).not.toContain('绑定将失效');
    expect(html).not.toContain('强制停止');
  });
  it('defaults manual uninstall to registration removal and requires separate approval of the deletion plan', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [fixture] } = await service.getSnapshot();
    const runtime = { ...fixture!, source: 'manual', availability: 'manual' } as const;
    const plan = await service.planPhpFiles('uninstall', runtime.id);
    plan.phpFiles.installDirectory = 'R:\\App\\Env\\php\\php8.5.11';
    const render = (manualRemoval: 'unregister' | 'delete-directory', props = {}) => renderToString(createSSRApp(PhpFilesConfirmDialog, {
      runtime, plan, action: 'uninstall', manualRemoval, ...props,
    }));
    plan.phpFiles.manualRemoval = 'unregister';
    const removal = await render('unregister');
    expect(removal).toContain('卸载手动登记的 PHP');
    expect(removal).toContain('仅移除登记与 MEnv 关联');
    expect(removal).toContain('后续扫描可能再次发现该版本');
    expect(removal).toContain('原 php.ini');
    expect(removal).toMatch(/<input[^>]*value="unregister"[^>]*checked/);
    expect(removal).not.toMatch(/<button[^>]*disabled[^>]*>确认移除<\/button>/);
    expect(removal).not.toContain('强制停止');

    const mismatched = await render('delete-directory');
    expect(mismatched).not.toContain('我确认永久删除上述外部目录');
    expect(mismatched).toMatch(/<button[^>]*disabled[^>]*>永久删除并卸载<\/button>/);

    plan.phpFiles.manualRemoval = 'delete-directory';
    plan.phpFiles.iniPath = plan.phpFiles.installDirectory + '\\php.ini';
    plan.phpFiles.processes = [{ pid: 43, executable: 'php.exe', createdAt: '12345' }];
    const deletion = await render('delete-directory');
    expect(deletion).toContain('永久删除外部 PHP');
    expect(deletion).toContain(plan.phpFiles.installDirectory);
    expect(deletion).toContain('随目录删除的 php.ini');
    expect(deletion).toContain(plan.phpFiles.iniPath);
    expect(deletion).toContain('PID 43');
    expect(deletion).toContain('我确认永久删除上述外部目录');
    expect(deletion).toMatch(/<button[^>]*disabled[^>]*>永久删除并卸载<\/button>/);

    const loading = await render('delete-directory', { plan: null, loading: true });
    expect(loading).toContain('正在生成计划');
    expect(loading).toMatch(/<fieldset[^>]*disabled/);
    expect(loading).not.toContain('PID 43');
    expect(await render('delete-directory', { stale: true })).toContain('刷新计划');
    const cleanup = await render('delete-directory', { cleanup: true });
    expect(cleanup).toContain('重试清理');
    expect(cleanup).not.toContain('PID 43');
    expect(cleanup).not.toContain('我确认永久删除');
  });

  it('shows exact deletion scope and default command impact with cancellation focused', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [runtime] } = await service.getSnapshot();
    const plan = await service.planPhpFiles('uninstall', runtime!.id);
    plan.phpFiles.iniPath = plan.phpFiles.installDirectory + '\\php.ini';
    plan.phpFiles.backupPaths = [];
    const html = await renderToString(createSSRApp(PhpFilesConfirmDialog, { runtime, plan, action: 'uninstall' }));

    expect(html).toContain('<dialog');
    expect(html).toMatch(/<button[^>]*autofocus[^>]*>取消<\/button>/);
    expect(html).toContain(plan.phpFiles.installDirectory);
    expect(html).toContain(plan.phpFiles.iniPath);
    expect(html).toContain('随目录删除的 php.ini');
    expect(html).toContain('历史备份会保留');
    expect(html).toContain('php83');
    expect(html).toContain('将移除 MEnv 的默认 php 映射');
    expect(html).toContain('未发现本版本运行中的 PHP 进程');
    expect(html).not.toContain('强制停止');
    const composerHtml = await renderToString(createSSRApp(PhpFilesConfirmDialog, {
      runtime, plan: { ...plan, phpCommands: { command: 'php83', previousDefaultId: runtime!.id, defaultId: null, bindings: {} } },
      action: 'uninstall', previousBindings: { composer: runtime!.id, composer83: runtime!.id },
    }));
    expect(composerHtml).toContain('移除 MEnv 的 composer、composer83 映射');
  });

  it('shows the interruption and the confirmed process scope on uninstall', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [runtime] } = await service.getSnapshot();
    const plan = await service.planPhpFiles('uninstall', runtime!.id);
    plan.phpFiles.processes = [{
      pid: 4321,
      executable: 'php-cgi.exe',
      createdAt: '134500000000000000',
    }];
    const html = await renderToString(createSSRApp(PhpFilesConfirmDialog, { runtime, plan, action: 'uninstall', stale: true }));
    expect(html).toContain('强制停止从此托管目录启动的 PHP 进程');
    expect(html).toContain('正在执行的任务会中断');
    expect(html).toContain('发现 1 个运行中的 PHP 进程');
    expect(html).toContain('php-cgi.exe（PID 4321）');
    expect(html).not.toContain('134500000000000000');
    expect(html).not.toContain('已启动的 PHP 进程继续运行');
    expect(html).toMatch(/<button[^>]*disabled[^>]*>确认卸载<\/button>/);

    const failed = await renderToString(createSSRApp(PhpFilesConfirmDialog, {
      runtime, plan, action: 'uninstall', error: '文件仍被占用',
    }));
    expect(failed).toContain('文件仍被占用');
    expect(failed).toContain('已停止的进程不会自动重启');
    expect(failed).not.toContain('发现 1 个运行中的 PHP 进程');

    const cleanup = await renderToString(createSSRApp(PhpFilesConfirmDialog, { runtime, plan, action: 'uninstall', cleanup: true }));
    expect(cleanup).toContain('重试清理');
    expect(cleanup).not.toContain('强制停止');
    expect(cleanup).not.toContain('PID 4321');
  });

  it('lists each matched website alongside other approved PHP processes', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [runtime] } = await service.getSnapshot();
    const plan = await service.planPhpFiles('uninstall', runtime!.id);
    plan.phpFiles.processes = [41, 42, 43].map((pid) => ({ pid, executable: 'php.exe', createdAt: '12345' }));
    const sitesByPid = new Map([
      [41, { name: '商城', endpoint: 'http://127.0.0.1:8000' }],
      [42, { name: '接口', endpoint: 'http://127.0.0.1:8001' }],
    ]);
    const html = await renderToString(createSSRApp(PhpFilesConfirmDialog, { runtime, plan, action: 'uninstall', sitesByPid }));
    expect(html).toContain('商城');
    expect(html).toContain('http://127.0.0.1:8001');
    expect(html).toContain('php.exe（PID 43）');
  });

  it('requires a fresh plan when an older native component omits the process scope', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [runtime] } = await service.getSnapshot();
    const plan = await service.planPhpFiles('uninstall', runtime!.id);
    delete plan.phpFiles.processes;
    const html = await renderToString(createSSRApp(PhpFilesConfirmDialog, { runtime, plan, action: 'uninstall' }));
    expect(html).toContain('此卸载计划未提供进程清单。请关闭弹窗并重新生成计划。');
    expect(html).not.toContain('未发现本版本运行中的 PHP 进程');
    expect(html).toMatch(/<button[^>]*disabled[^>]*>确认卸载<\/button>/);
  });

  it('keeps retry and failure visible after the core file change', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [runtime], pathLease } = await service.getSnapshot();
    const plan = await service.planPhpFiles('migrate', runtime!.id);
    plan.phpFiles.iniPath = plan.phpFiles.installDirectory + '\\php.ini';
    const preview = await renderToString(createSSRApp(PhpFilesConfirmDialog, { runtime, plan, action: 'migrate', previousBindings: pathLease.phpCommands }));
    expect(preview).toContain('已启动的 PHP 进程继续运行');
    expect(preview).toContain('随目录迁移的 php.ini');
    expect(preview).toContain(plan.phpFiles.iniPath);
    expect(preview).not.toContain('强制停止');
    expect(preview).toContain('composer、composer83 将指向 PHP 8.3.14');
    const html = await renderToString(createSSRApp(PhpFilesConfirmDialog, {
      runtime, plan, action: 'migrate', cleanup: true, error: '旧目录正被占用',
    }));
    expect(html).toContain(plan.phpFiles.destinationDirectory);
    expect(html).toContain('新目录已生效');
    expect(html).toContain('role="alert"');
    expect(html).toContain('旧目录正被占用');
    expect(html).toContain('重试清理');
    expect(html).not.toContain('确认迁移');
  });
});
