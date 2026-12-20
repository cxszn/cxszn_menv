import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { describe, expect, it } from 'vitest';
import type { RuntimeRecord } from '../types/runtime';
import PhpExtensionsPanel from './PhpExtensionsPanel.vue';
import { phpExtensionRows, type PhpExtensionManager } from './phpExtensionState';

const report = { builtIn: { json: '8.3' }, bundled: ['intl'], loaded: null, iniPath: 'C:\\PHP\\php.ini',
  hadStartupDiagnostics: false, warnings: [], options: [{ name: 'redis', fileName: 'php_redis.dll',
    installed: null, installedArtifactId: null, available: '6.2', artifactId: 'redis-6.2', canUpgrade: false, reason: null }] };
const rows = phpExtensionRows('extension=php_intl.dll', '', { extensions: ['php_intl.dll'], extensionDir: 'C:\\PHP\\ext' }, report);
const manager = { report, pending: null, busy: null, error: '', status: '', installedName: '' } as unknown as PhpExtensionManager;
const render = (extra: Record<string, unknown> = {}) => renderToString(createSSRApp(PhpExtensionsPanel, {
  rows, manager, runtime: { source: 'managed', path: 'C:\\PHP\\php.exe' } as RuntimeRecord,
  canEdit: true, blocked: false, dirty: true, ...extra,
}));

describe('PHP extension panel', () => {
  it('uses the saved configuration path and warns when PHP reported startup issues', async () => {
    const html = await render({ manager: { ...manager, report: { ...report, hadStartupDiagnostics: true } } });
    expect(html).toContain('PHP 启动时有诊断信息');
    expect(html).toContain('C:\\PHP\\php.ini');
  });
  it('shows independent declaration and probe states and explains the saved-configuration check', async () => {
    const html = await render();
    expect(html).toContain('内置');
    expect(html).toContain('随包');
    expect(html).toContain('第三方');
    expect(html).toContain('待启用');
    expect(html).toContain('尚未检查');
    expect(html).toContain('未安装');
    expect(html).toContain('检查会加载已保存配置及其中扩展');
    expect(html).toContain('未保存草稿不参与检查');
    expect(html).toMatch(/type="checkbox"[^>]*checked[^>]*disabled/);
  });

  it('prefills a missing website requirement without hiding an empty result', async () => {
    const html = await render({ initialExtension: 'ext-redis' });
    expect(html).toContain('value="redis"');
    expect(html).toContain('redis');
    expect(html).not.toContain('<code>intl</code>');
  });

  it('disables DLL installation for detected PHP while preserving existing ini editing', async () => {
    const html = await render({ runtime: { source: 'detected-unmanaged', path: 'C:\\PHP\\php.exe' } });
    expect(html).toContain('先登记');
    expect(html).toMatch(/<button[^>]*disabled[^>]*>安装…<\/button>/);
  });

  it('shows the bound plan target, version, source, size and unchanged ini scope', async () => {
    const html = await render({ manager: { ...manager, pending: { kind: 'plan', plan: {
      planId: 'p1', phpExtension: { action: 'install', artifactId: 'redis-6.2-fixed-source', name: 'redis', version: '6.2', previousVersion: null,
        dllPath: 'C:\\PHP\\ext\\php_redis.dll', sourceIdentity: 'official-fixed-source', size: 1048576,
        sha256: 'a'.repeat(64), phpBuild: '8.3-NTS-x64-VS16', manual: false },
    } } } });
    expect(html).toContain('C:\\PHP\\ext\\php_redis.dll');
    expect(html).toContain('6.2');
    expect(html).toContain('redis-6.2-fixed-source');
    expect(html).toContain('downloads.php.net');
    expect(html).not.toContain('official-fixed-source');
    expect(html).toContain('1.00 MiB');
    expect(html).toContain('下载包大小');
    expect(html).toContain('DLL SHA-256');
    expect(html).toContain('不会自动修改 php.ini');
    expect(html).toContain('确认下载并安装');
  });

  it('does not present uninstall as a version upgrade or a download', async () => {
    const html = await render({ manager: { ...manager, pending: { kind: 'plan', plan: {
      planId: 'p1', phpExtension: { action: 'uninstall', artifactId: 'redis-6.2', name: 'redis', version: '6.2', previousVersion: '6.2',
        dllPath: 'C:\\PHP\\ext\\php_redis.dll', sourceIdentity: 'private-file-id', size: 0,
        sha256: 'a'.repeat(64), phpBuild: '8.3-NTS-x64-VS16', manual: false },
    } } } });
    expect(html).not.toContain('6.2 → 6.2');
    expect(html).toContain('不下载文件');
    expect(html).not.toContain('private-file-id');
  });

  it.each(['install', 'upgrade', 'uninstall'])('explains Imagick mixed layout and bound file counts for %s', async (action) => {
    const html = await render({ manager: { ...manager, pending: { kind: 'plan', plan: {
      planId: 'imagick-plan', phpExtension: { action, artifactId: 'imagick-3.8.1-8.3-x64-nts', name: 'imagick',
        version: '3.8.1', previousVersion: null, dllPath: 'C:\\PHP\\ext\\menv-imagick\\php_imagick.dll',
        sourceIdentity: 'absent', size: 1048576, sha256: 'a'.repeat(64), phpBuild: '8.3-NTS-x64-VS16', manual: true,
        runtimeFileCount: 169, rootFileCount: 27 },
    } } } });
    expect(html).toContain('C:\\PHP\\ext\\menv-imagick');
    expect(html).toContain('169 个配套文件');
    expect(html).toContain('27 个核心 DLL');
    expect(html).toContain('143 个文件');
    expect(html).toContain('php.exe 同目录');
    expect(html).toContain('图片读取、转换与缩放');
    expect(html).toContain('downloads.php.net');
    expect(html).toContain('任何同名文件');
    expect(html).toContain('中止');
    expect(html).toContain('用户级 PATH 保持不变');
    expect(html).toContain('外部原件');
    expect(html).toContain('不会修改 extension_dir');
    expect(html).toContain('重启');
    expect(html).toContain('重新运行 PHP 命令');
  });

  it('warns about root DLL changes before generating a manual Imagick plan', async () => {
    const option = { ...report.options[0]!, name: 'imagick', artifactId: 'imagick-3.8.1', installedArtifactId: null };
    const html = await render({ runtime: { source: 'manual', path: 'D:\\PHP\\php.exe' }, manager: { ...manager,
      report: { ...report, options: [option] }, pending: { kind: 'external', action: 'install', artifactId: option.artifactId } } });
    expect(html).toContain('php.exe 同目录');
    expect(html).toContain('CORE_RL_*.dll');
    expect(html).toContain('ext\\menv-imagick');
    expect(html).toContain('任何同名文件');
    expect(html).toContain('用户级 PATH 保持不变');
    expect(html).toContain('允许本次生成计划');
  });

  it('requires updated MEnv launchers and websites for non-ASCII Imagick paths', async () => {
    const html = await render({ manager: { ...manager, pending: { kind: 'plan', plan: { planId: 'chinese-plan', phpExtension: {
      action: 'install', artifactId: 'imagick-3.8.1', name: 'imagick', version: '3.8.1', previousVersion: null,
      dllPath: 'D:\\开发环境\\PHP\\ext\\menv-imagick\\php_imagick.dll', phpBuild: '8.5-x64-nts', sourceIdentity: 'absent',
      sha256: 'a'.repeat(64), size: 1024, manual: true, runtimeFileCount: 169, rootFileCount: 27,
    } } } } });
    expect(html).toContain('MENV_IMAGICK_DIR');
    expect(html).toContain('新版 MEnv 命令');
    expect(html).toContain('网站启动');
  });

  it('offers a separate enable draft and guides a locked manual configuration to unlock first', async () => {
    const html = await render({ canEdit: false, manager: { ...manager, installedName: 'redis', status: 'redis 已安装，未修改 php.ini。' } });
    expect(html).toContain('启用 redis');
    expect(html).toContain('请先按配置页提示启用本次编辑');
    expect(html).toContain('未修改 php.ini');
  });
});
