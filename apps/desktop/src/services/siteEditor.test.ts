import { createSSRApp, effectScope, ref, type EffectScope } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import PhpServerDialog from '../components/PhpServerDialog.vue';
import PhpSiteExtensionResults from '../components/PhpSiteExtensionResults.vue';
import type { PhpSite, PhpSiteInspection, PhpSiteInspectionInput, RuntimeRecord } from '../types/runtime';
import { groupSiteExtensionRequirements, useSiteExtensionCheck, useSiteProjectEditor } from './siteEditor';

const root = 'D:\\Projects\\shop';
const context = { runtimeId: 'php-current', port: 8000, excludeSiteId: null };

function result(input: PhpSiteInspectionInput, overrides: Partial<PhpSiteInspection> = {}): PhpSiteInspection {
  const runDirectory = input.runDirectory ?? 'public';
  return {
    projectRoot: input.projectRoot, framework: 'laravel', runDirectory, directories: ['.', 'public', 'web'],
    docroot: runDirectory === '.' ? input.projectRoot : input.projectRoot + '\\' + runDirectory,
    entry: 'index.php', phpRequirement: '^8.2', phpCompatible: true, composerReady: true,
    laravelRouter: 'router.php', warnings: [], blockers: [], versionIniPath: 'D:\\MEnv\\php.ini',
    versionIniExists: false, portProblem: null, iniProblem: null, ...overrides,
  };
}

let scope: EffectScope;
beforeEach(() => { vi.useFakeTimers(); scope = effectScope(); });
afterEach(() => { scope.stop(); vi.useRealTimers(); });

describe('PHP website project editor', () => {
  it('suggests a project-local ini only after independent mode is chosen and the web root is a child', async () => {
    const inspect = vi.fn(async (input: PhpSiteInspectionInput) => result(input, {
      iniProblem: input.iniPath?.includes('.cxszn_menv') ? '文件尚未创建' : null,
    }));
    const editor = scope.run(() => useSiteProjectEditor(null, () => context, inspect, String))!;
    editor.projectRoot.value = root;
    await vi.advanceTimersByTimeAsync(600);
    expect(editor.iniMode.value).toBe('version');
    expect(inspect.mock.lastCall?.[0].iniMode).toBe('version');
    expect(inspect.mock.lastCall?.[0].iniPath).toBeNull();
    editor.iniMode.value = 'custom';
    await vi.advanceTimersByTimeAsync(600);
    expect(editor.iniPath.value).toBe(root + '\\.cxszn_menv\\php.ini');
    expect(inspect.mock.lastCall?.[0].iniPath).toBe(editor.iniPath.value);
    expect(editor.saveBlocked.value).toBe(true);
    editor.projectRoot.value = 'E:/Projects/店铺/';
    await vi.advanceTimersByTimeAsync(900);
    expect(editor.iniPath.value).toBe('E:\\Projects\\店铺\\.cxszn_menv\\php.ini');
    editor.runDirectory.value = '.';
    await vi.advanceTimersByTimeAsync(600);
    expect(editor.iniPath.value).toBe('');
    expect(inspect.mock.lastCall?.[0].iniPath).toBeNull();
  });

  it('preserves selected files and saved custom bindings when the suggestion changes', async () => {
    const original = 'D:\\Private\\original.ini';
    const seed = {
      docroot: root + '\\public',
      project: { projectRoot: root, runDirectory: 'public', framework: 'laravel', serverMode: 'auto', iniMode: 'custom', iniPath: original },
    } as const;
    const editor = scope.run(() => useSiteProjectEditor(seed, () => context, async (input) => result(input), String))!;
    await editor.refresh();
    expect(editor.iniPath.value).toBe(original);
    editor.iniPath.value = 'D:\\Private\\custom.ini';
    editor.projectRoot.value = 'E:\\store';
    await vi.advanceTimersByTimeAsync(600);
    expect(editor.iniPath.value).toBe('D:\\Private\\custom.ini');
    editor.useSuggestedIni();
    await vi.advanceTimersByTimeAsync(600);
    expect(editor.iniPath.value).toBe('E:\\store\\.cxszn_menv\\php.ini');
  });

  it('offers the project editor only for a recommended path verified by the native inspection', async () => {
    let iniStatus: Partial<PhpSiteInspection> = {
      iniProblem: '无法读取文件。', canCreateProjectIni: true,
    };
    const editor = scope.run(() => useSiteProjectEditor(null, () => context, async (input) => result(input, iniStatus), String))!;
    editor.projectRoot.value = root;
    editor.runDirectory.value = 'public';
    editor.iniMode.value = 'custom';
    await editor.refresh();
    expect(editor.projectIniAction.value).toBe('create');
    expect(editor.saveBlocked.value).toBe(true);

    iniStatus = { versionIniExists: true };
    await editor.refresh();
    expect(editor.projectIniAction.value).toBe('edit');
    expect(editor.saveBlocked.value).toBe(false);
    editor.iniPath.value = 'D:/Projects/shop/.CXszn_MEnv/php.ini';
    await editor.refresh();
    expect(editor.projectIniAction.value).toBe('edit');

    iniStatus = { iniProblem: '配置文件将被公开。', canCreateProjectIni: false };
    await editor.refresh();
    expect(editor.projectIniAction.value).toBeNull();
    expect(editor.saveBlocked.value).toBe(true);

    iniStatus = { versionIniExists: true };
    editor.iniPath.value = 'D:\\Private\\shared.ini';
    await editor.refresh();
    expect(editor.projectIniAction.value).toBeNull();
    expect(editor.saveBlocked.value).toBe(false);

    editor.useSuggestedIni();
    editor.runDirectory.value = '.';
    await editor.refresh();
    expect(editor.projectIniAction.value).toBeNull();
  });

  it('refreshes version configuration after editing it while keeping the website draft', async () => {
    let versionIniPath = 'D:\\AppData\\MEnv\\php.ini';
    const inspect = vi.fn(async (input: PhpSiteInspectionInput) => result(input, { versionIniExists: true, versionIniPath }));
    const editor = scope.run(() => useSiteProjectEditor(null, () => context, inspect, String))!;
    editor.projectRoot.value = root;
    editor.runDirectory.value = 'web';
    editor.iniMode.value = 'custom';
    editor.iniPath.value = 'D:\\Private\\draft.ini';
    editor.iniMode.value = 'version';
    await editor.refresh();
    expect(editor.report.value?.versionIniPath).toBe(versionIniPath);

    versionIniPath = 'D:\\PHP\\php.ini';
    await editor.refresh();
    expect(editor.report.value?.versionIniPath).toBe(versionIniPath);
    expect(editor.projectRoot.value).toBe(root);
    expect(editor.runDirectory.value).toBe('web');
    expect(editor.iniMode.value).toBe('version');
    editor.iniMode.value = 'custom';
    expect(editor.iniPath.value).toBe('D:\\Private\\draft.ini');
  });

  it('debounces project input, ignores obsolete reports, and restores a verified recommendation', async () => {
    let completeOld!: (value: PhpSiteInspection) => void;
    const inspect = vi.fn((input: PhpSiteInspectionInput) => input.runDirectory === null && inspect.mock.calls.length === 1
      ? new Promise<PhpSiteInspection>((resolve) => { completeOld = resolve; })
      : Promise.resolve(result(input)));
    const editor = scope.run(() => useSiteProjectEditor(null, () => context, inspect, String))!;

    editor.projectRoot.value = 'D:\\old';
    editor.projectRoot.value = root;
    await vi.advanceTimersByTimeAsync(299);
    expect(inspect).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    expect(inspect.mock.calls[0]?.[0]).toMatchObject({ projectRoot: root, runDirectory: null });

    editor.runDirectory.value = 'frontend\\web';
    expect(editor.saveBlocked.value).toBe(true);
    await vi.advanceTimersByTimeAsync(300);
    completeOld(result(inspect.mock.calls[0]![0]));
    await Promise.resolve();
    expect(editor.report.value?.docroot).toBe(root + '\\frontend/web');

    editor.runDirectory.value = null;
    await editor.refresh();
    expect(editor.report.value?.docroot).toBe(root + '\\public');
  });

  it.each([
    { docroot: root },
    { docroot: root, project: { projectRoot: root, runDirectory: '.', framework: 'php', serverMode: 'php', iniMode: 'minimal', iniPath: null } },
  ] as const)('requires an explicit configuration source when editing a legacy site', async (seed) => {
    const inspect = vi.fn(async (input: PhpSiteInspectionInput) => result(input));
    const legacy = scope.run(() => useSiteProjectEditor(seed, () => context, inspect, String))!;
    await legacy.refresh();
    expect(legacy.report.value?.docroot).toBe(root);
    expect(legacy.iniMode.value).toBe('');
    expect(legacy.saveBlocked.value).toBe(true);
    expect(legacy.startBlocked.value).toBe(true);
    legacy.iniMode.value = 'version';
    await legacy.refresh();
    expect(legacy.saveBlocked.value).toBe(false);
  });

  it('uses version configuration for a new site even when the version ini is missing', async () => {
    const selected = ref(context);
    const inspect = vi.fn(async (input: PhpSiteInspectionInput) => result(input, {
      versionIniExists: input.runtimeId === 'php-current',
      iniProblem: input.runtimeId === 'php-other' && input.iniMode === 'version' ? '配置文件不存在' : null,
    }));
    const fresh = scope.run(() => useSiteProjectEditor(null, () => selected.value, inspect, String))!;
    fresh.projectRoot.value = root;
    await vi.advanceTimersByTimeAsync(600);
    expect(fresh.iniMode.value).toBe('version');
    expect(fresh.saveBlocked.value).toBe(false);

    selected.value = { ...context, runtimeId: 'php-other' };
    await vi.advanceTimersByTimeAsync(300);
    expect(fresh.iniMode.value).toBe('version');
    expect(fresh.saveBlocked.value).toBe(true);
    fresh.iniMode.value = 'custom';
    await vi.advanceTimersByTimeAsync(300);
    expect(fresh.saveBlocked.value).toBe(false);
  });

  it('allows saving launch-only blockers and rejects port, ini and invalid path failures', async () => {
    const selected = ref(context);
    const inspect = vi.fn(async (input: PhpSiteInspectionInput) => result(input, {
      blockers: ['缺少 Composer 依赖'],
      iniProblem: input.iniMode === 'custom' ? '配置文件不存在' : null,
      portProblem: input.port === 6000 ? '端口 6000 受限' : null,
    }));
    const editor = scope.run(() => useSiteProjectEditor({ docroot: root }, () => selected.value, inspect, String))!;
    editor.iniMode.value = 'version';
    await editor.refresh();
    expect(editor.saveBlocked.value).toBe(false);
    expect(editor.startBlocked.value).toBe(true);

    selected.value = { ...context, port: 6000 };
    await editor.refresh();
    expect(editor.saveBlocked.value).toBe(true);
    selected.value = context;
    editor.iniMode.value = 'custom';
    await editor.refresh();
    expect(editor.saveBlocked.value).toBe(true);
    editor.iniMode.value = 'version';
    editor.runDirectory.value = '..\\private';
    await editor.refresh();
    expect(editor.saveBlocked.value).toBe(true);
    expect(editor.inspectError.value).toContain('相对路径');
  });

  it('stops waiting after a timeout and ignores its late result', async () => {
    let complete!: (value: PhpSiteInspection) => void;
    const inspect = vi.fn((_input: PhpSiteInspectionInput) => new Promise<PhpSiteInspection>((resolve) => { complete = resolve; }));
    const editor = scope.run(() => useSiteProjectEditor({ docroot: root }, () => context, inspect, String))!;
    const outstanding = editor.refresh();
    await vi.advanceTimersByTimeAsync(3000);
    expect(editor.inspectPending.value).toBe(false);
    expect(editor.inspectError.value).toContain('超时');
    complete(result(inspect.mock.calls[0]![0]));
    await outstanding;
    expect(editor.saveBlocked.value).toBe(true);
  });
});

describe('PHP website configuration form', () => {
  const runtime: RuntimeRecord = {
    id: context.runtimeId, family: 'php', name: 'PHP', version: '8.3.38', availability: 'manual', source: 'manual',
    path: 'D:\\PHP\\php.exe', activation: 'disabled', health: 'healthy', operation: 'idle',
    architecture: 'x64', lastCheckedAt: '', detail: '',
  };
  const site: PhpSite = {
    id: 'shop', name: '商城', runtimeId: runtime.id, version: runtime.version,
    executablePath: runtime.path!, docroot: root, port: 8000, createdAt: '', updatedAt: '', bindingRemoved: false,
  };
  const render = (existing: PhpSite | null, duplicateOf: PhpSite | null = null) => renderToString(createSSRApp(PhpServerDialog, {
    runtimes: [runtime], defaultId: runtime.id, sites: [], servers: [], site: existing, duplicateOf,
    chooseDocroot: async () => null, suggestPort: async () => 8000, inspectProject: async (input: PhpSiteInspectionInput) => result(input),
    checkExtensions: async () => ({ iniPath: null, requirements: [], warnings: [] }),
    chooseIni: async () => null, openIniDirectory: async () => {}, busy: false, preview: false, error: null, describeError: String,
  }));

  it('renders the same two sources and the actual ini target for third-party PHP', async () => {
    const html = await render(null);
    expect(html).toMatch(/<option value="version"[^>]* selected>PHP 版本配置<\/option>/);
    expect(html).toMatch(/<option value="custom"[^>]*>网站独立配置<\/option>/);
    expect(html).not.toContain('value="minimal"');
    expect(html).toContain('D:\\PHP\\php.ini');
    expect(html).toContain('第三方原目录');
  });

  it('renders a disabled legacy placeholder only for editing and applies the new default when duplicating', async () => {
    const html = await render(site);
    expect(html).toMatch(/<option value="" disabled[^>]* selected>旧版最小配置，请选择来源<\/option>/);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>仅保存<\/button>/);
    expect(html).toMatch(/<button[^>]*disabled[^>]*>保存并启动<\/button>/);

    const duplicate = await render(null, site);
    expect(duplicate).not.toContain('旧版最小配置，请选择来源');
    expect(duplicate).toMatch(/<option value="version"[^>]* selected>PHP 版本配置<\/option>/);
    expect(duplicate).toContain('另开端口');
    expect(duplicate).toContain('D:\\PHP\\php.ini');
  });

  it('explains the manual PHP probe and the separate handling of arbitrary ini files', async () => {
    const html = await render({
      ...site, project: {
        projectRoot: root, runDirectory: 'public', framework: 'laravel', serverMode: 'auto',
        iniMode: 'custom', iniPath: 'D:\\Private\\shared.ini',
      },
    });
    expect(html).toContain('手动检查扩展需求');
    expect(html).toContain('会加载所选 php.ini 及其配置的扩展');
    expect(html).toContain('不执行项目脚本');
    expect(html).toContain('自选配置 · 只读');
    expect(html).not.toContain('去扩展管理');
  });
});

describe('manual website extension check', () => {
  const input: PhpSiteInspectionInput = {
    ...context, port: null, projectRoot: root, runDirectory: 'public', serverMode: 'auto', iniMode: 'version', iniPath: null,
  };
  const result = { iniPath: 'D:\\PHP\\php.ini', requirements: [], warnings: [] };

  it('uses the current draft on demand and drops results after the PHP configuration changes', async () => {
    const draft = ref<PhpSiteInspectionInput>(input);
    const revision = ref(0);
    const check = vi.fn(async (_input: PhpSiteInspectionInput) => result);
    const editor = scope.run(() => useSiteExtensionCheck(() => draft.value, () => revision.value, check, String))!;

    draft.value = { ...input, iniMode: 'custom', iniPath: 'D:\\Private\\shop.ini' };
    expect(check).not.toHaveBeenCalled();
    await editor.run();
    expect(check).toHaveBeenCalledWith(draft.value);
    expect(editor.state.value).toEqual({ phase: 'ready', report: result });
    revision.value++;
    expect(editor.state.value).toEqual({ phase: 'stale' });
    expect(check).toHaveBeenCalledTimes(1);
  });

  it('discards stale and cancelled responses, and reports retry failures', async () => {
    const draft = ref<PhpSiteInspectionInput>(input);
    const check = vi.fn()
      .mockImplementationOnce(() => new Promise((resolve) => { complete = resolve; }))
      .mockImplementationOnce(() => new Promise((resolve) => { complete = resolve; }))
      .mockRejectedValueOnce(new Error('php.ini 无法加载'));
    let complete!: (value: typeof result) => void;
    const editor = scope.run(() => useSiteExtensionCheck(() => draft.value, () => 0, check, String))!;

    const first = editor.run();
    draft.value = { ...input, runDirectory: 'web' };
    complete(result);
    await first;
    expect(editor.state.value).toEqual({ phase: 'stale' });

    const second = editor.run();
    editor.cancel();
    complete(result);
    await second;
    expect(editor.state.value).toEqual({ phase: 'cancelled' });
    await editor.run();
    expect(editor.state.value).toEqual({ phase: 'error', message: 'Error: php.ini 无法加载' });
  });

  it('groups duplicate modules without losing distinct production and development constraints', () => {
    const production = {
      extension: 'redis', constraint: '^6.0', source: 'composer.json · require',
      devOnly: false, installedVersion: '5.3.0', status: 'versionMismatch',
    } as const;
    const development = {
      ...production, extension: 'ext-Redis', source: 'composer.lock · packages-dev · sample/testing',
      devOnly: true, constraint: 'dev-main', status: 'needsReview',
    } as const;
    const curl = { ...production, extension: 'curl', constraint: '*', status: 'satisfied' } as const;
    const missing = { ...production, extension: 'intl', installedVersion: null, status: 'missing' } as const;
    const requirements = [curl, production, development, production, missing];

    expect(groupSiteExtensionRequirements(requirements, true)).toEqual([
      { extension: 'intl', status: 'missing', declarations: [missing] },
      { extension: 'redis', status: 'versionMismatch', declarations: [production, development] },
      { extension: 'curl', status: 'satisfied', declarations: [curl] },
    ]);
    expect(groupSiteExtensionRequirements(requirements, false)[1]?.declarations).toEqual([production]);
  });

  it.each([true, false])('offers a per-extension shortcut only for an editable configuration (%s)', async (canManage) => {
    const html = await renderToString(createSSRApp(PhpSiteExtensionResults, {
      canManage,
      report: {
        iniPath: 'D:\\Private\\shop.ini', warnings: ['composer.lock 不可读取。'],
        requirements: [
          { extension: 'redis', constraint: '^6.0', source: 'composer.json', devOnly: false, installedVersion: null, status: 'missing' },
          { extension: 'redis', constraint: '^6.2', source: '开发依赖样例', devOnly: true, installedVersion: null, status: 'missing' },
        ],
      },
    }));
    expect(html).toContain('1 项扩展');
    expect(html).toContain('包含开发依赖');
    expect(html).toContain('^6.0');
    expect(html).toContain('^6.2');
    expect(html).toContain('composer.lock 不可读取。');
    expect(html.includes('aria-label="去扩展管理处理 ext-redis"')).toBe(canManage);
  });
});
