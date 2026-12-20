import { describe, expect, it } from 'vitest';
import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { createMockRuntimeService } from '../services/mockRuntimeService';
import ConfirmDialog from './ConfirmDialog.vue';

describe('PHP command confirmation', () => {
  it('shows Composer when refreshing an existing set of commands', async () => {
    const { runtimes, pathLease } = await createMockRuntimeService().getSnapshot();
    const runtime = runtimes[0]!;
    const html = await renderToString(createSSRApp(ConfirmDialog, {
      runtime, action: 'enable', updating: true, previousBindings: pathLease.phpCommands,
      commands: { command: 'php83', previousDefaultId: runtime.id, defaultId: runtime.id, bindings: pathLease.phpCommands },
      runtimeLabels: {},
    }));
    expect(html).toContain('将更新 PHP 8.3.14 的 php、php83、composer、composer83 命令。');
  });

  it('includes the replaced PHP build and default change in the same-minor preview', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const previous = runtimes[0]!;
    const runtime = { ...previous, id: 'new', path: 'R:\\Tools\\php-ts\\php.exe', ts: 'ts' as const };
    const html = await renderToString(createSSRApp(ConfirmDialog, {
      runtime, action: 'enable', replacedPath: previous.path,
      previousBindings: { composer: previous.id, composer83: previous.id },
      commands: { command: 'php83', replacedRuntimeId: previous.id, previousDefaultId: previous.id, defaultId: runtime.id,
        bindings: { php83: runtime.id, composer: runtime.id, composer83: runtime.id } },
      runtimeLabels: { [previous.id]: 'PHP 8.3.14 (x64 · NTS)', [runtime.id]: 'PHP 8.3.14 (x64 · TS)' },
    }));
    expect(html).toContain('php83');
    expect(html).toContain('PHP 8.3.14 (x64 · NTS)');
    expect(html).toContain(previous.path);
    expect(html).toContain('MEnv 默认 php');
    expect(html).toContain('PHP 8.3.14 (x64 · TS)');
    expect(html).toContain(runtime.path);
    expect(html).toContain('composer、composer83 将指向 PHP 8.3.14 (x64 · TS)');
  });

  it('describes removing only the MEnv default mapping on disable', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const runtime = runtimes[0]!;
    const html = await renderToString(createSSRApp(ConfirmDialog, {
      runtime, action: 'disable',
      previousBindings: { composer: runtime.id, composer83: runtime.id },
      commands: { command: 'php83', previousDefaultId: runtime.id, defaultId: null, bindings: {} },
      runtimeLabels: {},
    }));
    expect(html).toContain('移除 MEnv 的默认 php 映射');
    expect(html).toContain('其他已启用的 PHP 版本会保留');
    expect(html).toContain('移除 MEnv 的 composer、composer83 映射');
  });

  it('explains Composer support when setting an old PHP as default', async () => {
    const { runtimes } = await createMockRuntimeService().getSnapshot();
    const runtime = { ...runtimes[0]!, version: '5.6.40' };
    const html = await renderToString(createSSRApp(ConfirmDialog, {
      runtime, action: 'set-default', previousBindings: { composer: 'other', composer83: 'other' },
      commands: { command: 'php56', previousDefaultId: 'other', defaultId: runtime.id, bindings: { php: runtime.id, composer83: 'other' } },
      runtimeLabels: {},
    }));
    expect(html).toContain('移除 MEnv 的 composer 映射');
    expect(html).toContain('Composer 2.11.4 要求 PHP ≥ 7.2.5');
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
