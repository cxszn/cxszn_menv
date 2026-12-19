import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { describe, expect, it } from 'vitest';
import PhpInstallConfirmDialog from './PhpInstallConfirmDialog.vue';
import type { RuntimeCatalogArtifact } from '../types/runtime';

const artifact: RuntimeCatalogArtifact = {
  artifactId: 'php-8.5.11-nts-x64', family: 'php', version: '8.5.11',
  architecture: 'x64', threadSafety: 'nts', lifecycle: 'supported',
  legacy: false, archival: false, installed: false, available: true,
};
const installDirectory = 'R:\\App\\MEnv\\env\\php\\8.5.11';

describe('PHP install confirmation recovery', () => {
  it('shows the exact install directory before offering to download', async () => {
    const html = await renderToString(createSSRApp(PhpInstallConfirmDialog, { artifact, installDirectory }));
    expect(html).toContain('安装目录');
    expect(html).toContain(installDirectory);
    expect(html).toContain(installDirectory + '\\php.exe');
    expect(html).toContain(installDirectory + '\\php.ini');
    expect(html).toContain('确认下载');
  });

  it('offers a distinct way to close a failed installation while preserving its plan', async () => {
    const html = await renderToString(createSSRApp(PhpInstallConfirmDialog, {
      artifact, installDirectory, error: 'OPERATION_NOT_CANCELLABLE',
    }));
    expect(html).toContain('关闭（保留计划）');
    expect(html).toContain('OPERATION_NOT_CANCELLABLE');
  });

  it('does not offer dismiss before an error and disables it during an operation', async () => {
    const ready = await renderToString(createSSRApp(PhpInstallConfirmDialog, { artifact, installDirectory }));
    expect(ready).not.toContain('关闭（保留计划）');
    const busy = await renderToString(createSSRApp(PhpInstallConfirmDialog, {
      artifact, installDirectory, error: 'Failed', busy: true,
    }));
    expect(busy).toMatch(/<button[^>]*disabled[^>]*>关闭（保留计划）<\/button>/);
  });
});
