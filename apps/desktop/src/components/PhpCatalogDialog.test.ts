import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { describe, expect, it } from 'vitest';
import PhpCatalogDialog from './PhpCatalogDialog.vue';
import type { RuntimeCatalogArtifact } from '../types/runtime';

const signed: RuntimeCatalogArtifact = {
  artifactId: 'php-8.5.11-nts-x64', family: 'php', version: '8.5.11',
  architecture: 'x64', threadSafety: 'nts', lifecycle: 'supported',
  legacy: false, archival: false, installed: false, available: true,
};

describe('PHP catalog refresh', () => {
  it('shows newly discovered versions and offers installation only for signed entries', async () => {
    const html = await renderToString(createSSRApp(PhpCatalogDialog, {
      open: true,
      artifacts: [
        { ...signed, artifactId: 'php-official-8.6.1-nts-x64', version: '8.6.1', officialOnly: true, available: false },
        signed,
      ],
      refreshStatus: '已从 PHP 官网更新版本列表',
    }));
    expect(html).toContain('PHP 8.6.1');
    expect(html).toContain('待 MEnv 签名');
    expect(html).toContain('已从 PHP 官网更新版本列表');
    expect(html.match(/下载并安装/g)).toHaveLength(1);
    expect(html.match(/catalog-download/g)).toHaveLength(1);
  });

  it('keeps previously loaded entries visible while refreshing or after a failure', async () => {
    for (const options of [{ loading: true }, { error: '读取 PHP 官网版本失败，已保留现有列表' }]) {
      const html = await renderToString(createSSRApp(PhpCatalogDialog, {
        open: true, artifacts: [signed], ...options,
      }));
      expect(html).toContain('PHP 8.5.11');
      if (options.error) expect(html).toContain(options.error);
    }
  });

  it('offers an independent managed installation when only an external version matches', async () => {
    const html = await renderToString(createSSRApp(PhpCatalogDialog, {
      open: true, artifacts: [{ ...signed, installed: true }],
      runtimes: [{ family: 'php', version: signed.version, architecture: 'x64', ts: 'nts', source: 'manual', availability: 'manual', path: 'C:\\PHP\\php.exe' }],
    }));
    expect(html).toContain('安装托管版');
    expect(html).not.toContain('已登记');
  });
});
