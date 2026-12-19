import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { expect, it } from 'vitest';
import { createMockRuntimeService } from '../services/mockRuntimeService';
import PhpImportDialog from './PhpImportDialog.vue';

it('opens a native PHP import dialog with the path input focused and confirmation locked', async () => {
  const service = createMockRuntimeService();
  const { runtimes } = await service.getSnapshot();
  const html = await renderToString(createSSRApp(PhpImportDialog, {
    service, runtimes, describeError: (_error: unknown, fallback: string) => fallback,
  }));
  expect(html).toContain('<dialog');
  expect(html).toContain('手动导入 PHP');
  expect(html).toContain('不会复制文件或自动启用 PHP');
  expect(html).toMatch(/<input[^>]*id="php-import-path"[^>]*autofocus/);
  expect(html).toMatch(/<button[^>]*disabled[^>]*>确认登记<\/button>/);
});
