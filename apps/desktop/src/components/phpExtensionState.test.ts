import { describe, expect, it, vi } from 'vitest';
import type { PhpExtensionReport, PhpIniProject, RuntimeRecord, RuntimeService } from '../types/runtime';
import { createPhpExtensionManager, phpExtensionRows } from './phpExtensionState';

const runtime = { id: 'php-8.3', source: 'managed' } as RuntimeRecord;
const report: PhpExtensionReport = {
  builtIn: { Core: '8.3', json: '8.3' }, bundled: ['intl', 'opcache'], loaded: null,
  iniPath: 'C:\\PHP\\php.ini', hadStartupDiagnostics: false, warnings: [],
  options: [{ name: 'redis', fileName: 'php_redis.dll', installed: null, installedArtifactId: null,
    available: '6.2', artifactId: 'redis-6.2', canUpgrade: false, reason: null }],
};
const inventory = { extensions: ['php_intl.dll', 'php_opcache.dll', 'php_unknown.dll'], extensionDir: 'C:\\PHP\\ext' };

describe('PHP extension rows', () => {
  it('keeps loaded custom modules visible and shows failed declarations when the file is missing', () => {
    const draft = 'extension=php_missing.dll';
    const rows = phpExtensionRows(draft, draft, inventory, { ...report, loaded: { external: '1.0' } });
    expect(rows.find(({ name }) => name === 'external')).toMatchObject({ state: 'loaded', fileName: null, canUninstall: false });
    expect(rows.find(({ name }) => name === 'missing')?.state).toBe('load-failed');
  });
  it('includes built-in, bundled, unknown local DLLs and uninstalled signed candidates', () => {
    const rows = phpExtensionRows('', '', inventory, report);
    expect(rows.find(({ name }) => name === 'json')).toMatchObject({ origin: 'built-in', state: 'loaded' });
    expect(rows.find(({ name }) => name === 'intl')).toMatchObject({ origin: 'bundled', state: 'unchecked' });
    expect(rows.find(({ name }) => name === 'unknown')).toMatchObject({ origin: 'local', state: 'unchecked' });
    expect(rows.find(({ name }) => name === 'redis')).toMatchObject({ origin: 'third-party', state: 'not-installed' });
  });

  it('keeps draft declaration separate from saved-config load results', () => {
    const rows = phpExtensionRows('extension=php_intl.dll\n', 'zend_extension=php_opcache.dll\n', inventory, {
      ...report, loaded: { 'Zend OPcache': '8.3' }, hadStartupDiagnostics: true,
    });
    expect(rows.find(({ name }) => name === 'intl')).toMatchObject({ declaration: 'enable', state: 'not-enabled' });
    expect(rows.find(({ name }) => name === 'opcache')).toMatchObject({ declaration: 'disable', state: 'loaded' });
    const failed = phpExtensionRows('extension=php_intl.dll\n', 'extension=php_intl.dll\n', inventory, { ...report, loaded: {} });
    expect(failed.find(({ name }) => name === 'intl')).toMatchObject({ declaration: 'enabled', state: 'load-failed' });
  });

  it('never offers to overwrite an external same-name DLL or uninstall an unowned package', () => {
    const rows = phpExtensionRows('', '', { ...inventory, extensions: ['php_redis.dll'] }, report);
    expect(rows.find(({ name }) => name === 'redis')).toMatchObject({ canInstall: false, canUninstall: false });
  });

  it('uses the refreshed managed package DLL for a previously missing declaration', () => {
    const updated = { ...report, options: [{ ...report.options[0]!, installed: '6.2', installedArtifactId: 'redis-6.2' }] };
    const rows = phpExtensionRows('extension=php_redis.dll', 'extension=php_redis.dll', inventory, updated);
    expect(rows.find(({ name }) => name === 'redis')).toMatchObject({ fileName: 'php_redis.dll', canUninstall: true });
  });

  it('recognizes only the owned private Imagick path and keeps external declarations distinct', () => {
    const installed = { ...report, options: [{ ...report.options[0]!, name: 'imagick', fileName: 'php_imagick.dll',
      installed: '3.8.1', installedArtifactId: 'imagick-3.8.1', available: '3.8.1', artifactId: 'imagick-3.8.1' }] };
    const dllPath = inventory.extensionDir + '\\menv-imagick\\php_imagick.dll';
    const content = `extension="${dllPath}"`;
    const [row] = phpExtensionRows(content, content, { ...inventory, extensions: [] }, { ...installed, builtIn: {} });
    expect(row).toMatchObject({ name: 'imagick', dllPath, fileName: 'php_imagick.dll', declaration: 'enabled', canUninstall: true });
    expect(row?.customPath).toBeUndefined();
    const chineseInventory = { extensions: [], extensionDir: 'D:\\开发环境\\PHP\\ext' };
    const variable = 'extension="${MENV_IMAGICK_DIR}\\php_imagick.dll"';
    const chinese = phpExtensionRows(variable, variable, chineseInventory, installed).find(({ name }) => name === 'imagick');
    expect(chinese).toMatchObject({ active: 1, declaration: 'enabled', canUninstall: true });
    expect(chinese?.customPath).toBeUndefined();
    const external = phpExtensionRows('extension=php_imagick.dll', 'extension=php_imagick.dll', inventory, installed);
    expect(external.find(({ name }) => name === 'imagick')?.customPath).toBe(true);
    const unowned = { ...installed, options: [{ ...installed.options[0]!, installedArtifactId: null }] };
    expect(phpExtensionRows('', '', inventory, unowned).find(({ name }) => name === 'imagick'))
      .toMatchObject({ fileName: null, canUninstall: false });
    const absent = { ...installed, options: [{ ...installed.options[0]!, installed: null }] };
    expect(phpExtensionRows('', '', inventory, absent).find(({ name }) => name === 'imagick'))
      .toMatchObject({ fileName: null, canUninstall: false });
    expect(phpExtensionRows('extension="D:\\Other\\php_imagick.dll"', '', inventory, unowned).find(({ name }) => name === 'imagick'))
      .toMatchObject({ customPath: true, canInstall: false, canUninstall: false });
  });
});

function fixture(source: RuntimeRecord['source'] = 'managed', project?: PhpIniProject) {
  const binding = { action: 'install', artifactId: 'redis-6.2', name: 'redis', version: '6.2', previousVersion: null,
    dllPath: 'C:\\PHP\\ext\\php_redis.dll', phpBuild: '8.3-NTS-x64-VS16', sourceIdentity: 'signed-catalog',
    sha256: 'a'.repeat(64), size: 1000, manual: source === 'manual' };
  const service = {
    listPhpExtensions: vi.fn().mockResolvedValue(report),
    planPhpExtension: vi.fn().mockResolvedValue({ planId: 'plan-1', phpExtension: binding }),
    applyPhpExtension: vi.fn().mockResolvedValue(undefined),
  };
  const changed = vi.fn().mockResolvedValue(undefined);
  const manager = createPhpExtensionManager({ service: service as unknown as RuntimeService,
    runtime: { ...runtime, source }, project, changed });
  return { manager, service, changed };
}

describe('PHP extension actions', () => {
  it('clears previous probe results after a failed recheck and stale install tips after configuration save', async () => {
    const { manager, service } = fixture();
    service.listPhpExtensions.mockResolvedValueOnce({ ...report, loaded: { redis: '6.3' } });
    await manager.load(true);
    service.listPhpExtensions.mockRejectedValueOnce(new Error('probe failed'));
    await manager.load(true);
    expect(manager.report?.loaded).toBeNull();
    manager.installedName = 'redis';
    manager.status = 'redis 已安装';
    await manager.load(false, true);
    expect(manager.installedName).toBe('');
    expect(manager.status).toBe('');
  });
  it('reads with -n by default and only checks the saved project configuration when explicitly requested', async () => {
    const project = { projectRoot: 'C:\\Site', runDirectory: 'public' };
    const { manager, service } = fixture('managed', project);
    await manager.load();
    expect(service.listPhpExtensions).toHaveBeenLastCalledWith('php-8.3', false, project);
    await manager.load(true);
    expect(service.listPhpExtensions).toHaveBeenLastCalledWith('php-8.3', true, project);
  });

  it('requires a separate external confirmation before generating every manual action plan', async () => {
    const { manager, service } = fixture('manual');
    await manager.request('install', 'redis-6.2');
    expect(service.planPhpExtension).not.toHaveBeenCalled();
    expect(manager.pending?.kind).toBe('external');
    await manager.confirm();
    expect(service.planPhpExtension).toHaveBeenLastCalledWith('php-8.3', 'install', 'redis-6.2', true);
    expect(service.applyPhpExtension).not.toHaveBeenCalled();
    await manager.confirm();
    expect(service.applyPhpExtension).toHaveBeenCalledWith('plan-1');
    await manager.request('uninstall', 'redis-6.2');
    expect(manager.pending?.kind).toBe('external');
    expect(service.planPhpExtension).toHaveBeenCalledTimes(1);
  });

  it('blocks DLL management for unregistered detected PHP and never applies on a first click', async () => {
    const detected = fixture('detected-unmanaged');
    await detected.manager.request('install', 'redis-6.2');
    expect(detected.service.planPhpExtension).not.toHaveBeenCalled();
    expect(detected.manager.error).toContain('登记');
    const managed = fixture();
    await managed.manager.request('install', 'redis-6.2');
    expect(managed.manager.pending?.kind).toBe('plan');
    expect(managed.service.applyPhpExtension).not.toHaveBeenCalled();
  });

  it('refreshes only after successful apply and never saves php.ini as part of installation', async () => {
    const { manager, service, changed } = fixture();
    await manager.request('install', 'redis-6.2');
    await manager.confirm();
    expect(changed).toHaveBeenCalledWith('redis', 'install');
    expect(service.listPhpExtensions).toHaveBeenLastCalledWith('php-8.3', false, undefined);
    expect(manager.status).toContain('未修改 php.ini');
    expect(manager.pending).toBeNull();
  });

  it('preserves confirmation and reports a failed apply without claiming success', async () => {
    const { manager, service, changed } = fixture();
    service.applyPhpExtension.mockRejectedValueOnce(new Error('目标已变化'));
    await manager.request('install', 'redis-6.2');
    await manager.confirm();
    expect(manager.error).toContain('目标已变化');
    expect(manager.pending?.kind).toBe('plan');
    expect(changed).not.toHaveBeenCalled();
    expect(manager.status).toBe('');
  });

  it('retains a refresh error after successful apply without retrying the write', async () => {
    const { manager, service, changed } = fixture();
    changed.mockRejectedValueOnce(new Error('无法重读 DLL'));
    await manager.request('install', 'redis-6.2');
    await manager.confirm();
    expect(manager.error).toContain('列表刷新未完成');
    expect(manager.error).toContain('无法重读 DLL');
    expect(manager.pending).toBeNull();
    expect(service.applyPhpExtension).toHaveBeenCalledTimes(1);
  });
});
