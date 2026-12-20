import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { describe, expect, it } from 'vitest';
import type { PhpServerState } from '../services/phpServer';
import { createMockRuntimeService } from '../services/mockRuntimeService';
import type { PhpSite, RuntimeRecord } from '../types/runtime';
import PhpServerDialog from './PhpServerDialog.vue';
import PhpSiteConfirmDialog from './PhpSiteConfirmDialog.vue';
import SiteManagement from './SiteManagement.vue';
import RuntimeList from './RuntimeList.vue';

const runtime: RuntimeRecord = {
  id: 'php-nts', family: 'php', name: 'PHP', version: '8.3.38', architecture: 'x64',
  availability: 'manual', source: 'manual', activation: 'disabled', health: 'healthy', operation: 'idle',
  path: 'D:\\php-nts\\php.exe', detail: '', lastCheckedAt: '', ts: 'nts',
};
const site: PhpSite = {
  id: 'shop', runtimeId: 'php-removed', version: '8.3.38', executablePath: 'D:\\old-php\\php.exe',
  name: '商城', docroot: 'D:\\shop\\public', port: 8000, createdAt: '', updatedAt: '', bindingRemoved: true,
};
const running: PhpServerState = {
  ...site, siteId: site.id, serverId: 'server', endpoint: 'http://127.0.0.1:8000', pid: 12, phase: 'running', error: '',
};
const legacySite = { ...site, runtimeId: runtime.id, executablePath: runtime.path!, bindingRemoved: false };
const project = {
  projectRoot: 'D:\\shop', runDirectory: 'public', framework: 'laravel',
  serverMode: 'auto', iniMode: 'custom', iniPath: 'D:\\config\\shop.ini',
} as const;
const projectSite: PhpSite = { ...legacySite, project };

describe('website management', () => {
  const render = (servers: PhpServerState[], initialRuntimeId: string | null = null, websites = [site],
    changedIniServerIds?: Set<string>) => renderToString(createSSRApp(SiteManagement, {
    service: createMockRuntimeService(), websites, runtimes: [runtime], defaultId: null, servers,
    initialRuntimeId, loading: false, error: '', preview: false, describeError: String,
    ...(changedIniServerIds ? { changedIniServerIds } : {}),
  }));

  it('allows stopping an active server even after the PHP binding was removed', async () => {
    const html = await render([running]);
    expect(html).toContain('运行中');
    expect(html).toContain('PHP 登记已移除');
    expect(html).toMatch(/<button(?![^>]*disabled)[^>]*aria-label="停止 商城"[^>]*>停止<\/button>/);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>重启<\/button>/);
  });

  it('disables starting an unavailable binding while keeping recovery actions available', async () => {
    const html = await render([]);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>启动<\/button>/);
    expect(html).toContain('编辑');
    expect(html).toContain('移除配置');
    expect(html).toContain('D:\\shop\\public');
  });

  it('honors the runtime filter without providing another create entry', async () => {
    const html = await render([running], runtime.id);
    expect(html).toContain('清除筛选');
    expect(html).not.toContain('商城');
    expect(html.match(/新增网站/g)).toHaveLength(1);
  });

  it('shows the current address and actual PHP after the saved configuration changes', async () => {
    const edited = { ...site, runtimeId: runtime.id, executablePath: runtime.path!, port: 8001, bindingRemoved: false };
    const html = await render([{ ...running, endpoint: '127.0.0.1:8000' }], site.runtimeId, [edited]);
    expect(html).toContain('配置待重启');
    expect(html).toContain('打开 商城（http://127.0.0.1:8000）');
    expect(html).toContain('重启后访问 http://127.0.0.1:8001');
    expect(html).toContain('D:\\old-php\\php.exe');
  });

  it('shows the framework, relative directory, modes and complete project paths', async () => {
    const html = await render([], null, [projectSite]);
    expect(html).toContain('Laravel');
    expect(html).toContain('自动 → Laravel 开发服务器');
    expect(html).toContain('网站独立配置');
    expect(html).toContain('public');
    expect(html).toContain(`title="${projectSite.docroot}"`);
    expect(html).toContain(`title="${project.iniPath}"`);
    expect(html).toContain('查看项目与运行目录');
    expect(html).toMatch(/<button[^>]*aria-haspopup="dialog"[^>]*>启动<\/button>/);
  });

  it.each([
    { projectRoot: 'D:\\old-shop' },
    { runDirectory: 'web' },
    { serverMode: 'php' as const },
    { iniMode: 'minimal' as const, iniPath: null },
    { iniPath: 'D:\\config\\old-shop.ini' },
  ])('reports current and pending settings after a project setting changes (%j)', async (previous) => {
    const html = await render([{ ...running, ...legacySite, project: { ...project, ...previous } }], null, [projectSite]);
    expect(html).toContain('配置待重启');
    expect(html).toContain('当前运行');
    expect(html).toContain('待生效');
    expect(html).toContain(previous.iniPath || project.iniPath);
  });

  it('treats the legacy project defaults as unchanged when only the site name changes', async () => {
    const edited: PhpSite = {
      ...legacySite, name: '商城新版', project: {
        projectRoot: legacySite.docroot, runDirectory: '.', framework: 'custom',
        serverMode: 'php', iniMode: 'minimal', iniPath: null,
      },
    };
    const html = await render([{ ...running, ...legacySite }], null, [edited]);
    expect(html).toContain('PHP 内置服务器');
    expect(html).toContain('旧版最小配置');
    expect(html).not.toContain('配置待重启');
  });

  it('keeps stopped sites editable and refreshable when readiness blocks launch', async () => {
    const broken = { ...projectSite, problem: '缺少 Laravel 路由脚本' };
    const html = await render([], null, [broken]);
    expect(html).toContain(broken.problem);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>启动<\/button>/);
    expect(html).toMatch(/<button(?![^>]*disabled)[^>]*>编辑<\/button>/);
    expect(html).toMatch(/<button(?![^>]*disabled)[^>]*>移除配置<\/button>/);
    expect(html).toContain('重新检查');
  });

  it('keeps the stop action available when a running project becomes unready', async () => {
    const broken = { ...projectSite, problem: '独立 php.ini 已移除' };
    const html = await render([{ ...running, ...projectSite }], null, [broken]);
    expect(html).toContain(broken.problem);
    expect(html).toMatch(/<button(?![^>]*disabled)[^>]*aria-label="停止 商城"[^>]*>停止<\/button>/);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>重启<\/button>/);
  });

  it('offers diagnosis for a saved site whose ini is missing, but not an unsaved server', async () => {
    const broken = { ...projectSite, problem: '独立 php.ini 已移除', canDiagnose: true };
    const sessionServer: PhpServerState = {
      serverId: 'temporary', runtimeId: running.runtimeId, executablePath: running.executablePath,
      version: running.version, name: '临时网站', docroot: running.docroot, port: 8001,
      endpoint: 'http://127.0.0.1:8001', phase: 'running', error: '',
    };
    const html = await render([sessionServer], null, [broken]);
    expect(html.match(/>忽略 php\.ini 启动<\/button>/g)).toHaveLength(1);
    expect(html).toMatch(/<button(?![^>]*disabled)[^>]*aria-haspopup="dialog"[^>]*>忽略 php\.ini 启动<\/button>/);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>启动<\/button>/);
  });

  it('disables diagnosis with other readiness problems or while stopping', async () => {
    const blocked = await render([], null, [{ ...projectSite, problem: '项目不可用', canDiagnose: false }]);
    const stopping = await render([{ ...running, ...projectSite, phase: 'stopping' }], null, [projectSite]);
    for (const html of [blocked, stopping]) {
      expect(html).toMatch(/<button[^>]*disabled[^>]*>忽略 php\.ini 启动<\/button>/);
    }
  });

  it('keeps saved configuration visible while a diagnostic instance is running', async () => {
    const eligible = { ...projectSite, canDiagnose: true };
    const html = await render([{ ...running, ...projectSite, diagnostic: true }], null, [eligible]);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>忽略 php\.ini 启动<\/button>/);
    const restored = await render([{ ...running, ...projectSite }], null, [eligible]);
    expect(restored).toMatch(/<button(?![^>]*disabled)[^>]*>忽略 php\.ini 启动<\/button>/);
    expect(html).toContain('诊断模式');
    expect(html).toContain('本次未加载 php.ini');
    expect(html).toContain('网站独立配置');
    expect(html).toContain(project.iniPath);
    expect(html).not.toContain('配置待重启');
  });

  it('never offers a second minimal start for legacy sites', async () => {
    const html = await render([], null, [legacySite]);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>忽略 php\.ini 启动<\/button>/);
  });

  it('shows a restart hint only for the instance affected by a configuration file save', async () => {
    const current = { ...running, ...projectSite };
    const changed = new Set([current.serverId]);
    const html = await render([current], null, [projectSite], changed);
    const replaced = await render([{ ...current, serverId: 'new-server' }], null, [projectSite], changed);
    expect(html).toContain('配置已保存，重启网站后生效');
    expect(replaced).not.toContain('配置已保存，重启网站后生效');
  });

  it('offers configuration editing and extensions for the fixed project ini only', async () => {
    const managedPath = 'D:\\shop\\.cxszn_menv\\php.ini';
    const fixed = await render([], null, [{ ...projectSite, project: { ...project, iniPath: managedPath } }]);
    const other = await render([], null, [projectSite]);
    const publicPath = await render([], null, [{
      ...projectSite, docroot: project.projectRoot, project: { ...project, iniPath: managedPath, runDirectory: '.' },
    }]);
    expect(fixed).toContain('编辑配置与扩展');
    expect(other).toContain('自选路径 · 只读');
    expect(other).not.toContain('编辑配置与扩展');
    expect(publicPath).not.toContain('编辑配置与扩展');
  });

  it('reveals the selected historical PHP when navigating from a website', async () => {
    const previous = { ...runtime, id: 'old-installation', version: '8.3.35' };
    const html = await renderToString(createSSRApp(RuntimeList, {
      groups: [{ key: 'php83', current: runtime, history: [previous] }], artifacts: [], commands: {},
      defaultId: null, selectedId: previous.id, pendingId: null, changingFiles: null, filesBlocked: () => false,
      retainedIds: new Set<string>(), upgradeBlocked: false, siteCount: () => 1, runningSiteCount: () => 0,
    }));
    expect(html).toContain('runtime-row-old-installation');
    expect(html).toContain('PHP 8.3.35');
  });

  it('shows the failure and retry even if there is no process log', async () => {
    const config = { ...site, runtimeId: runtime.id, executablePath: runtime.path!, bindingRemoved: false };
    const html = await render([{ ...running, phase: 'failed', error: '端口已被占用', logsAvailable: false }], null, [config]);
    expect(html).toContain('启动失败');
    expect(html).toContain('端口已被占用');
    expect(html).toContain('重试');
    expect(html).not.toContain('查看 商城 的日志');
  });

  it('distinguishes same-version PHP installations in the site form', async () => {
    const ts = { ...runtime, id: 'php-ts', path: 'D:\\php-ts\\php.exe', ts: 'ts' as const };
    const { siteId: _siteId, ...sessionServer } = running;
    const html = await renderToString(createSSRApp(PhpServerDialog, {
      runtimes: [runtime, ts], defaultId: ts.id, sites: [], servers: [sessionServer], site: null,
      chooseDocroot: async () => null, suggestPort: async () => 8000,
      inspectProject: createMockRuntimeService().inspectPhpSiteProject, checkExtensions: createMockRuntimeService().checkPhpSiteExtensions, chooseIni: async () => null,
      openIniDirectory: async () => {}, busy: false, preview: false, error: null, describeError: String,
    }));
    expect(html).toContain('NTS');
    expect(html).toContain('D:\\php-nts\\php.exe');
    expect(html).toContain('TS');
    expect(html).toContain('D:\\php-ts\\php.exe');
    expect(html).toContain('仅保存');
    expect(html).toContain('保存并启动');
  });

  it.each(['manual', 'managed'] as const)('shows the same version ini label for %s installations', async (availability) => {
    const versionSite = { ...projectSite, project: { ...project, iniMode: 'version' as const, iniPath: null } };
    const installation = { ...runtime, availability, source: availability };
    const saved = await renderToString(createSSRApp(SiteManagement, {
      service: createMockRuntimeService(), websites: [versionSite], runtimes: [installation], defaultId: null,
      servers: [], initialRuntimeId: null, loading: false, error: '', preview: false, describeError: String,
    }));
    expect(saved).toContain('PHP 版本配置');
    expect(saved.includes('第三方安装配置')).toBe(availability === 'manual');
  });

  it('shows the reported legacy path and migration status in the website confirmation', async () => {
    const versionIniPath = 'D:\\AppData\\MEnv\\config\\php-nts\\php.ini';
    const html = await renderToString(createSSRApp(PhpSiteConfirmDialog, {
      site: { ...projectSite, project: { ...project, iniMode: 'version', iniPath: null } },
      runtime: { ...runtime, availability: 'managed', source: 'managed' }, versionIni: { versionIniPath, versionIniExists: true },
      serverId: null, action: 'save', restartNeeded: false, busy: false, error: '',
    }));
    expect(html).toContain(versionIniPath);
    expect(html).toContain('旧版配置，待迁移');
  });

  it('uses the reported sibling file without marking it as legacy', async () => {
    const versionIniPath = 'd:/PHP-NTS/php.ini';
    const html = await renderToString(createSSRApp(PhpSiteConfirmDialog, {
      site: { ...projectSite, project: { ...project, iniMode: 'version', iniPath: null } },
      runtime: { ...runtime, availability: 'managed', source: 'managed' }, versionIni: { versionIniPath, versionIniExists: true },
      serverId: null, action: 'save', restartNeeded: false, busy: false, error: '',
    }));
    expect(html).toContain(versionIniPath);
    expect(html).not.toContain('旧版配置，待迁移');
  });

  it('retains the saved custom path when opening the editor', async () => {
    const html = await renderToString(createSSRApp(PhpServerDialog, {
      runtimes: [runtime], defaultId: runtime.id, sites: [], servers: [], site: projectSite,
      chooseDocroot: async () => null, suggestPort: async () => 8000,
      inspectProject: createMockRuntimeService().inspectPhpSiteProject, checkExtensions: createMockRuntimeService().checkPhpSiteExtensions, chooseIni: async () => null,
      openIniDirectory: async () => {}, busy: false, preview: false, error: null, describeError: String,
    }));
    expect(html).toContain(project.iniPath);
  });

  it('summarizes removal of a running website and preservation of files before confirmation', async () => {
    const html = await renderToString(createSSRApp(PhpSiteConfirmDialog, {
      site, serverId: running.serverId, running, action: 'remove', restartNeeded: false, busy: false, error: '',
    }));
    expect(html).toContain('先停止此网站，再移除配置。网站目录和文件会保留。');
    expect(html).toContain(site.executablePath);
    expect(html).toContain(site.docroot);
    expect(html).toContain(running.endpoint);
    expect(html).toContain('确认移除配置');
  });

  it('shows the planned paths, startup settings, process and trust warning before restarting', async () => {
    const html = await renderToString(createSSRApp(PhpSiteConfirmDialog, {
      site: projectSite, serverId: running.serverId, running,
      action: 'restart', restartNeeded: false, busy: false, error: '',
    }));
    expect(html).toContain('项目根目录');
    expect(html).toContain('实际运行目录');
    expect(html).toContain(project.projectRoot);
    expect(html).toContain(projectSite.docroot);
    expect(html).toContain(projectSite.executablePath);
    expect(html).toContain('自动 → Laravel 开发服务器');
    expect(html).toContain('网站独立配置');
    expect(html).toContain(project.iniPath);
    expect(html).toContain('PID 12');
    expect(html).toContain('请确认项目和配置文件来源可信');
  });

  it('requests trust for starting an existing site with a custom ini without saving it again', async () => {
    const html = await renderToString(createSSRApp(PhpSiteConfirmDialog, {
      site: { ...projectSite, project: { ...project, serverMode: 'php' } }, serverId: null,
      action: 'start-only', restartNeeded: false, busy: false, error: '',
    }));
    expect(html).toContain('按已保存的配置启动此网站');
    expect(html).toContain('独立 php.ini 可加载其中配置的 PHP 扩展');
    expect(html).toContain(project.iniPath);
    expect(html).not.toContain('框架路由脚本');
    expect(html).not.toContain('保存并启动');
  });

  it.each([null, running])('confirms a one-off diagnostic launch with the current instance when present (%j)', async (current) => {
    const html = await renderToString(createSSRApp(PhpSiteConfirmDialog, {
      site: projectSite, serverId: current?.serverId ?? null, running: current ?? undefined,
      action: 'diagnose', restartNeeded: false, busy: false, error: '',
    }));
    expect(html).toContain('本次忽略 php.ini');
    expect(html).toContain('不会修改网站配置');
    expect(html).toContain('按已保存的设置');
    expect(html.includes('PID 12')).toBe(Boolean(current));
    expect(html).toContain(current ? '停止并以诊断模式启动' : '以诊断模式启动');
    expect(html).toMatch(/<button[^>]*autofocus[^>]*>取消<\/button>/);
    expect(html).toContain('Laravel 模式会执行项目内的框架路由脚本');
    expect(html).not.toContain('独立 php.ini 可加载');
  });
});
