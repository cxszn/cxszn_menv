import { describe, expect, it } from 'vitest';
import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { createMockRuntimeService } from '../services/mockRuntimeService';
import ConfirmDialog from './ConfirmDialog.vue';

describe('PHP command confirmation', () => {
  it('includes the replaced PHP build and default change in the same-minor preview', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const previous = runtimes[0]!;
    const runtime = { ...previous, id: 'new', path: 'R:\\Tools\\php-ts\\php.exe', ts: 'ts' as const };
    const html = await renderToString(createSSRApp(ConfirmDialog, {
      runtime, action: 'enable', replacedPath: previous.path,
      commands: { command: 'php83', replacedRuntimeId: previous.id, previousDefaultId: previous.id, defaultId: runtime.id },
      runtimeLabels: { [previous.id]: 'PHP 8.3.14 (x64 · NTS)', [runtime.id]: 'PHP 8.3.14 (x64 · TS)' },
    }));
    expect(html).toContain('php83');
    expect(html).toContain('PHP 8.3.14 (x64 · NTS)');
    expect(html).toContain(previous.path);
    expect(html).toContain('MEnv 默认 php');
    expect(html).toContain('PHP 8.3.14 (x64 · TS)');
    expect(html).toContain(runtime.path);
  });

  it('describes removing only the MEnv default mapping on disable', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const runtime = runtimes[0]!;
    const html = await renderToString(createSSRApp(ConfirmDialog, {
      runtime, action: 'disable',
      commands: { command: 'php83', previousDefaultId: runtime.id, defaultId: null },
      runtimeLabels: {},
    }));
    expect(html).toContain('移除 MEnv 的默认 php 映射');
    expect(html).toContain('其他已启用的 PHP 版本会保留');
  });

  it('previews retaining the minor command when disabling a duplicate legacy activation', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const runtime = runtimes[0]!;
    const html = await renderToString(createSSRApp(ConfirmDialog, {
      runtime, action: 'disable',
      commands: { command: 'php83', previousDefaultId: runtime.id, defaultId: null, bindings: { php83: 'other-83' } },
      runtimeLabels: { 'other-83': 'PHP 8.3.35' },
    }));
    expect(html).toContain('php83 将指向 PHP 8.3.35');
    expect(html).toContain('移除 MEnv 的默认 php 映射');
  });
});
