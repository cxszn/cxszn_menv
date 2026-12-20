import { beforeEach, describe, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { mapEnvironmentSnapshot, createTauriRuntimeService, TauriRuntimeError } from './tauriRuntimeService';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }));

const invokeMock = vi.mocked(invoke);

describe('Tauri runtime mapping', () => {
  beforeEach(() => invokeMock.mockReset());

  it('keeps the effective PHP configuration probe explicit and forwards the website inspection', async () => {
    const runtimeId = 'runtime';
    const project = { projectRoot: 'D:\\Example', runDirectory: 'public' };
    const input = { ...project, runtimeId, port: null, excludeSiteId: null, serverMode: 'php', iniMode: 'minimal', iniPath: null } as const;
    const report = { builtIn: { json: '8.3.38' }, bundled: [], loaded: null, iniPath: null, hadStartupDiagnostics: false, options: [], warnings: [] };
    const loaded = { ...report, loaded: report.builtIn };
    const site = { iniPath: null, requirements: [], warnings: [] };
    invokeMock.mockResolvedValueOnce({ ok: true, result: report })
      .mockResolvedValueOnce({ ok: true, result: loaded })
      .mockResolvedValueOnce({ ok: true, result: site });
    const service = createTauriRuntimeService();
    await expect(service.listPhpExtensions(runtimeId, false)).resolves.toEqual(report);
    await expect(service.listPhpExtensions(runtimeId, true, project)).resolves.toEqual(loaded);
    await expect(service.checkPhpSiteExtensions(input)).resolves.toEqual(site);
    expect(invokeMock.mock.calls).toEqual([
      ['list_php_extensions', { runtimeId, checkLoaded: false, project: null }],
      ['list_php_extensions', { runtimeId, checkLoaded: true, project }],
      ['check_php_site_extensions', { input }],
    ]);
  });

  it('keeps the native extension binding and confirmation token for retries after a lost response', async () => {
    const runtimeId = 'runtime';
    const binding = {
      action: 'upgrade', artifactId: 'redis-6.2.0', name: 'redis', version: '6.2.0', previousVersion: '6.1.0',
      dllPath: 'R:\\PHP\\ext\\php_redis.dll', phpBuild: '8.3-nts-x64', sourceIdentity: 'preview',
      sha256: 'a'.repeat(64), size: 8192, manual: true,
    };
    const plan = { planId: 'extension-plan', request: { action: 'manage-php-extension', runtimeId }, phpExtension: binding };
    const token = { value: 'mock-confirmation' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: plan })
      .mockResolvedValueOnce({ ok: true, result: token })
      .mockRejectedValueOnce(new Error('response lost'))
      .mockResolvedValueOnce({ ok: true, result: { operationId: 'extension-op', status: 'running' } })
      .mockResolvedValueOnce({ ok: true, result: { operationId: 'extension-op', status: 'succeeded' } });
    const service = createTauriRuntimeService();
    await expect(service.applyPhpExtension(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
    const approved = await service.planPhpExtension(runtimeId, 'upgrade', binding.artifactId, true);
    expect(approved).toEqual({ planId: plan.planId, phpExtension: binding });
    approved.phpExtension.dllPath = 'other';
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('plan_php_extension', {
      runtimeId, artifactId: binding.artifactId, action: 'upgrade', externalConfirmed: true, idempotencyKey: expect.any(String),
    });
    await expect(service.applyPhpExtension(plan.planId)).rejects.toThrow('response lost');
    await expect(service.applyPhpExtension(plan.planId)).rejects.toThrow(/未完成/);
    await expect(service.applyPhpExtension(plan.planId)).resolves.toBeUndefined();
    expect(invokeMock.mock.calls.slice(1)).toEqual([
      ['issue_confirmation_token', { plan }],
      ['apply_php_extension', { plan, confirmationToken: token }],
      ['apply_php_extension', { plan, confirmationToken: token }],
      ['apply_php_extension', { plan, confirmationToken: token }],
    ]);
  });

  it('keeps discovered PHP disabled and exposes its executable path', () => {
    const snapshot = mapEnvironmentSnapshot({
      runtimes: [{
        id: 'php:win:r:\\app\\env\\php\\php8.5.11\\php.exe',
        family: 'php',
        version: '8.5.11',
        executablePath: 'R:\\App\\Env\\php\\php8.5.11\\php.exe',
        rootPath: 'R:\\App\\Env\\php\\php8.5.11',
        architecture: 'x64',
        threadSafety: 'nts',
        ownership: 'detected-unmanaged',
        availability: 'detected-unmanaged',
        activation: 'disabled',
        health: 'healthy',
        ini: { source: 'none', path: null },
        legacy: false,
        diagnostics: [],
        lastCheckedAt: 'now',
      }],
      pathLease: { enabled: false, runtimeId: null },
      operations: [],
      updatedAt: 'now',
    });

    expect(snapshot.runtimes[0]).toMatchObject({
      version: '8.5.11',
      path: 'R:\\App\\Env\\php\\php8.5.11\\php.exe',
      availability: 'detected-unmanaged',
      activation: 'disabled',
      source: 'detected-unmanaged',
    });
  });

  it('maps Node discovery without presenting PHP TS/NTS details', () => {
    const snapshot = mapEnvironmentSnapshot({
      runtimes: [{
        id: 'node:win:c:\\nodejs\\node.exe',
        family: 'node',
        version: '22.15.0',
        executablePath: 'C:\\nodejs\\node.exe',
        rootPath: 'C:\\nodejs',
        architecture: 'x64',
        threadSafety: 'unknown',
        ownership: 'detected-unmanaged',
        availability: 'detected-unmanaged',
        activation: 'disabled',
        health: 'healthy',
        ini: { source: 'unknown', path: null },
        legacy: false,
        diagnostics: [],
        lastCheckedAt: 'now',
      }],
      pathLease: { enabled: false, runtimeId: null },
      operations: [],
      updatedAt: 'now',
    });

    expect(snapshot.runtimes[0]).toMatchObject({
      family: 'node',
      version: '22.15.0',
      detail: 'x64',
    });
  });

  it('preserves native error code and recovery hints for failed enable operations', async () => {
    invokeMock.mockResolvedValue({
      schema_version: '1',
      request_id: 'request-1',
      ok: false,
      error: {
        code: 'PLATFORM_ERROR',
        message: 'create PHP shim hard link (target and bin must share a volume)',
        retryable: false,
        next_actions: ['Retry after changing the shim volume.'],
      },
    });

    await expect(createTauriRuntimeService().getSnapshot()).rejects.toMatchObject({
      name: 'TauriRuntimeError',
      code: 'PLATFORM_ERROR',
      retryable: false,
      nextActions: ['Retry after changing the shim volume.'],
    } satisfies Partial<TauriRuntimeError>);
  });

  it('only uses the last completed scan time and labels saved site operations', () => {
    const raw = {
      runtimes: [], pathLease: { enabled: false, runtimeId: null }, updatedAt: '2026-12-19T01:00:00Z',
      operations: [
        { operationId: 'save', action: 'save-site', runtimeId: 'php-id', status: 'succeeded', updatedAt: 'now' },
        { operationId: 'remove', action: 'remove-site', runtimeId: 'php-id', status: 'succeeded', updatedAt: 'now' },
      ] as const,
    };
    const input = { ...raw, operations: [...raw.operations] };
    expect(mapEnvironmentSnapshot(input).lastScanAt).toBeNull();
    const scanned = mapEnvironmentSnapshot({ ...input, lastScanAt: '2026-12-18T09:00:00Z' });
    expect(scanned.lastScanAt).toBe('2026-12-18T09:00:00Z');
    expect(scanned.activities.map(({ title }) => title)).toEqual(['移除网站 php-id', '保存网站 php-id']);
  });

  it('uses separate native commands to select a site ini and inspect a project', async () => {
    const service = createTauriRuntimeService();
    const iniPath = 'C:\\Projects\\config\\site.ini';
    const input = {
      projectRoot: 'C:\\Projects\\demo', runDirectory: 'public', runtimeId: 'php-id', port: 8000,
      excludeSiteId: 'edited-site', iniMode: 'custom', iniPath, serverMode: 'auto',
    } as const;
    const result = { framework: 'laravel', docroot: 'C:\\Projects\\demo\\public' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: iniPath })
      .mockResolvedValueOnce({ ok: true, result: null })
      .mockResolvedValueOnce({ ok: true, result });

    await expect(service.choosePhpSiteIni()).resolves.toBe(iniPath);
    await expect(service.choosePhpSiteIni()).resolves.toBeNull();
    await expect(service.inspectPhpSiteProject(input)).resolves.toEqual(result);
    expect(invokeMock.mock.calls).toEqual([
      ['choose_php_site_ini', undefined],
      ['choose_php_site_ini', undefined],
      ['inspect_php_site_project', { input }],
    ]);
  });

  it('binds site changes to confirmed native plans and starts or opens by site ID', async () => {
    const service = createTauriRuntimeService();
    const project = {
      projectRoot: 'C:\\Projects\\demo', framework: 'laravel', runDirectory: 'public',
      serverMode: 'auto', iniMode: 'version', iniPath: null,
    } as const;
    const draft = {
      id: 'site-id', runtimeId: 'php-id', name: '本地网站', docroot: 'C:\\Projects\\demo\\public',
      port: 8000, allowDuplicate: true, project,
    };
    const site = {
      id: 'site-id', runtimeId: draft.runtimeId, name: draft.name, docroot: draft.docroot, port: draft.port, project,
      executablePath: 'R:\\PHP\\php.exe', version: '8.3.14', createdAt: '2026-12-18T01:00:00Z',
      updatedAt: '2026-12-19T01:00:00Z', bindingRemoved: false,
    };
    const binding = { site, serverId: 'running-id', allowDuplicate: true };
    const plan = { planId: 'save-site-plan', request: { actor: 'desktop-ui', action: 'save-site' }, phpSite: binding };
    const removePlan = { ...plan, planId: 'remove-site-plan', request: { actor: 'desktop-ui', action: 'remove-site' } };
    const token = { value: 'test-token' };
    const server = { serverId: 'new-server-id', siteId: site.id, project };
    for (const result of [[site], plan, token, null, 8000, server, null, removePlan]) {
      invokeMock.mockResolvedValueOnce({ ok: true, result });
    }

    await expect(service.listPhpSites()).resolves.toEqual([site]);
    const preview = await service.planPhpSite(draft, site.id);
    expect(preview).toEqual({ planId: plan.planId, site, serverId: binding.serverId });
    preview.site.name = '修改界面副本';
    preview.site.project!.runDirectory = '.';
    await service.applyPhpSite(plan.planId);
    await expect(service.suggestPhpServerPort(site.id)).resolves.toBe(8000);
    await expect(service.startSavedPhpSite(site.id)).resolves.toEqual(server);
    await service.openPhpSiteDirectory(site.id);
    await service.planPhpSite(null, site.id);
    service.cancelPhpSite(removePlan.planId);
    await expect(service.applyPhpSite(removePlan.planId)).rejects.toThrow('PLAN_REQUIRED');

    expect(invokeMock.mock.calls).toEqual([
      ['list_php_sites', undefined],
      ['plan_php_site', { draft, siteId: site.id, idempotencyKey: expect.any(String) }],
      ['issue_confirmation_token', { plan }],
      ['apply_php_site', { plan, confirmationToken: token }],
      ['suggest_php_server_port', { excludeSiteId: site.id }],
      ['start_php_site', { siteId: site.id }],
      ['open_php_site_directory', { siteId: site.id }],
      ['plan_php_site', { draft: null, siteId: site.id, idempotencyKey: expect.any(String) }],
    ]);
  });

  it('replays a site apply with its original approval when the native response is lost', async () => {
    const service = createTauriRuntimeService();
    const draft = { id: null, runtimeId: 'php-id', name: '本地网站', docroot: 'C:\\Projects\\demo', port: 8000, allowDuplicate: false };
    const saved = {
      planId: 'saved-plan', request: { actor: 'desktop-ui', action: 'save-site' },
      phpSite: { site: { id: 'site-id' }, serverId: null, allowDuplicate: false },
    };
    const removed = {
      ...saved, planId: 'removed-plan', request: { actor: 'desktop-ui', action: 'remove-site' },
    };
    const saveToken = { value: 'save-test-token' };
    const removeToken = { value: 'remove-test-token' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: saved })
      .mockResolvedValueOnce({ ok: true, result: saveToken })
      .mockRejectedValueOnce(new Error('Native response lost'))
      .mockResolvedValueOnce({ ok: true, result: removed })
      .mockResolvedValueOnce({ ok: true, result: removeToken })
      .mockRejectedValueOnce(new Error('Native response lost'))
      .mockImplementationOnce(async (command) => command === 'apply_php_site'
        ? { ok: true, result: { operationId: 'already-committed' } }
        : { ok: false, error: { code: 'PLAN_STALE', message: 'State already changed', retryable: true, next_actions: [] } });

    await service.planPhpSite(draft, null);
    await expect(service.applyPhpSite(saved.planId)).rejects.toThrow('Native response lost');
    await service.planPhpSite(null, 'site-id');
    await expect(service.applyPhpSite(removed.planId)).rejects.toThrow('Native response lost');
    await expect(service.applyPhpSite(saved.planId)).resolves.toBeUndefined();
    await expect(service.applyPhpSite(saved.planId)).rejects.toThrow('PLAN_REQUIRED');
    service.cancelPhpSite(removed.planId);
    await expect(service.applyPhpSite(removed.planId)).rejects.toThrow('PLAN_REQUIRED');
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'apply_php_site', { plan: saved, confirmationToken: saveToken });
    expect(invokeMock).toHaveBeenNthCalledWith(6, 'apply_php_site', { plan: removed, confirmationToken: removeToken });
    expect(invokeMock).toHaveBeenNthCalledWith(7, 'apply_php_site', { plan: saved, confirmationToken: saveToken });
    expect(invokeMock).toHaveBeenCalledTimes(7);
  });

  it('preserves command previews in the native plan and maps the lease independently of the default', async () => {
    const state = {
      runtimes: [],
      pathLease: { enabled: true, runtimeId: null, phpCommands: { php85: 'other', composer85: 'other' }, entries: ['C:\\MEnv\\bin'] },
      operations: [],
      updatedAt: 'now',
    };
    const phpCommands = { command: 'php83', previousDefaultId: 'previous', defaultId: null, bindings: state.pathLease.phpCommands };
    const plan = { planId: 'disable-plan', request: { actor: 'desktop-ui', action: 'disable' }, phpCommands };
    const token = { value: 'test-token' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: plan })
      .mockResolvedValueOnce({ ok: true, result: token })
      .mockResolvedValueOnce({ ok: true, result: null })
      .mockResolvedValueOnce({ ok: true, result: state });
    const service = createTauriRuntimeService();

    await expect(service.planPhpChange('disable', 'previous')).resolves.toEqual({ planId: 'disable-plan', phpCommands });
    await service.applyPhpChange(plan.planId);
    await expect(service.getSnapshot()).resolves.toHaveProperty('pathLease', {
      enabled: true, runtimeId: null, phpCommands: { php85: 'other', composer85: 'other' },
    });
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'plan_environment_change', {
      request: {
        action: 'disable', family: 'php', runtimeId: 'previous', targetRuntimeId: null,
        actor: 'desktop-ui', idempotencyKey: expect.any(String),
      },
    });
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'issue_confirmation_token', { plan });
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'apply_environment_change', { plan, confirmationToken: token });
  });

  it('rejects a command plan that cannot preview its PHP impact', async () => {
    invokeMock.mockResolvedValueOnce({ ok: true, result: { planId: 'legacy-plan' } });
    const service = createTauriRuntimeService();
    await expect(service.planPhpChange('enable', 'runtime')).rejects.toThrow('变更计划缺少 PHP 命令信息');
    await expect(service.applyPhpChange('legacy-plan')).rejects.toThrow('PLAN_REQUIRED');
    expect(invokeMock).toHaveBeenCalledTimes(1);
  });

  it('binds the ini read fingerprint and shared draft to planning and confirmation', async () => {
    const source = {
      runtimeId: 'ini-runtime', path: 'R:\\PHP\\php.ini', content: '; old',
      truncated: false, sourceSha256: 'a'.repeat(64), targetPath: 'R:\\PHP\\php.ini',
      extensionDir: 'R:\\PHP\\ext', extensions: ['php_mbstring.dll'],
    } as const;
    const plan = {
      planId: 'ini-save', request: { actor: 'desktop-ui', action: 'save-ini' },
      iniSave: { targetPath: source.targetPath, contentSha256: 'b'.repeat(64) },
      backupSource: { path: source.path, sha256: source.sourceSha256 },
    };
    const token = { value: 'test-token' };
    const result = { runtimeId: source.runtimeId, path: source.targetPath, backupPath: null, operationId: 'save' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: source })
      .mockResolvedValueOnce({ ok: true, result: plan })
      .mockResolvedValueOnce({ ok: true, result: token })
      .mockResolvedValueOnce({ ok: true, result })
      .mockResolvedValueOnce({ ok: true, result: plan });
    const service = createTauriRuntimeService();
    const read = await service.readPhpIni(source.runtimeId);
    expect(read).toEqual(source);
    const content = 'extension=mbstring';

    await expect(service.planPhpIniSave(read, content)).resolves.toEqual({ planId: plan.planId, targetPath: source.targetPath });
    await expect(service.applyPhpIniSave(plan.planId)).resolves.toEqual(result);
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'plan_php_ini_save', {
      runtimeId: source.runtimeId, idempotencyKey: expect.any(String),
      sourcePath: source.path, sourceSha256: source.sourceSha256, content,
    });
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'issue_confirmation_token', { plan });
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'apply_php_ini_save', { plan, confirmationToken: token, content });
    await service.planPhpIniSave(read, content);
    service.cancelPhpIniSave(plan.planId);
    await expect(service.applyPhpIniSave(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
    expect(invokeMock).toHaveBeenCalledTimes(5);
  });

  it('passes the external confirmation and old configuration binding to the native save planner', async () => {
    const runtimeId = 'ini-runtime';
    const targetPath = 'R:\\PHP\\php.ini';
    const legacy = { path: 'C:\\MEnv\\config\\php.ini', sha256: 'a'.repeat(64), content: 'memory_limit=256M' };
    const source = {
      runtimeId, path: null, sourceSha256: null, targetPath, content: '', truncated: false,
      extensionDir: 'R:\\PHP\\ext', extensions: [], legacy,
    } as const;
    const options = { externalConfirmed: true, legacy: { path: legacy.path, sha256: legacy.sha256 } };
    invokeMock.mockResolvedValueOnce({ ok: true, result: source })
      .mockResolvedValueOnce({ ok: true, result: { planId: 'ini-save', iniSave: { targetPath } } })
      .mockResolvedValueOnce({ ok: true, result: null });

    const service = createTauriRuntimeService();
    const read = await service.readPhpIni(runtimeId);
    expect(read).toEqual(source);
    await expect(service.planPhpIniSave(read, legacy.content, options)).resolves.toEqual({ planId: 'ini-save', targetPath });
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'plan_php_ini_save', {
      runtimeId, idempotencyKey: expect.any(String), sourcePath: null, sourceSha256: null, content: legacy.content, options,
    });
    await expect(service.openPhpIniDirectory(runtimeId)).resolves.toBeUndefined();
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'open_php_ini_directory', { runtimeId });
  });

  it('forwards project and template identity through the native ini plan and confirmation', async () => {
    const project = { projectRoot: 'D:\\Demo', runDirectory: 'public' };
    const template = { path: 'R:\\PHP\\php.ini', content: 'memory_limit=256M', sha256: 'a'.repeat(64) };
    const source = {
      runtimeId: 'php-id', path: null, content: '', sourceSha256: null, project, template,
      targetPath: 'D:\\Demo\\.cxszn_menv\\php.ini', truncated: false, extensionDir: 'R:\\PHP\\ext', extensions: [],
    };
    const templateSource = { path: template.path, sha256: template.sha256 };
    const plan = { planId: 'ini-save', iniSave: { targetPath: source.targetPath, project, template: templateSource } };
    const token = { value: 'test-token' };
    const result = { runtimeId: source.runtimeId, path: source.targetPath, backupPath: null, operationId: 'save' };
    for (const item of [source, plan, token, result]) invokeMock.mockResolvedValueOnce({ ok: true, result: item });

    const service = createTauriRuntimeService();
    const read = await service.readPhpIni(source.runtimeId, project);
    expect(read).toEqual(source);
    await service.planPhpIniSave(read, template.content);
    await expect(service.applyPhpIniSave(plan.planId)).resolves.toEqual(result);
    expect(invokeMock.mock.calls).toEqual([
      ['read_php_ini', { runtimeId: source.runtimeId, project }],
      ['plan_php_ini_save', {
        runtimeId: source.runtimeId, idempotencyKey: expect.any(String), sourcePath: null, sourceSha256: null,
        content: template.content, project, templateSource,
      }],
      ['issue_confirmation_token', { plan }],
      ['apply_php_ini_save', { plan, confirmationToken: token, content: template.content }],
    ]);
  });

  it('passes the stopped or running instance identity to the native diagnosis command', async () => {
    const service = createTauriRuntimeService();
    const server = { siteId: 'site', serverId: 'new', diagnostic: true };
    invokeMock.mockResolvedValue({ ok: true, result: server });
    for (const expectedServerId of [null, 'running']) {
      await expect(service.diagnosePhpSite('site', expectedServerId)).resolves.toEqual(server);
      expect(invokeMock).toHaveBeenLastCalledWith('diagnose_php_site', { siteId: 'site', expectedServerId });
    }
  });

  it('maps the verified PHP catalog without treating artifacts as installed', async () => {
    invokeMock.mockResolvedValueOnce({
      schema_version: '1',
      request_id: 'catalog-1',
      ok: true,
      result: {
        artifacts: [{
          artifact_id: 'php-8.4.26-nts-x64',
          runtime_family: 'php',
          version: '8.4.26',
          arch: 'x86_64',
          thread_safety: 'nts',
          lifecycle: 'supported',
          file_name: 'php-8.4.26.zip',
          size_bytes: 123,
        }],
      },
    }).mockResolvedValueOnce({
      schema_version: '1',
      request_id: 'state-1',
      ok: true,
      result: {
        runtimes: [],
        pathLease: { enabled: false, runtimeId: null },
        operations: [],
        updatedAt: 'now',
      },
    });

    await expect(createTauriRuntimeService().listPhpCatalog()).resolves.toEqual([{
      artifactId: 'php-8.4.26-nts-x64',
      family: 'php',
      version: '8.4.26',
      architecture: 'x64',
      threadSafety: 'nts',
      lifecycle: 'supported',
      legacy: false,
      archival: false,
      available: true,
      installed: false,
      fileName: 'php-8.4.26.zip',
      sizeBytes: 123,
    }]);
  });

  it('requests the official refresh only when selected and keeps newly listed releases unavailable', async () => {
    invokeMock.mockResolvedValueOnce({
      ok: true,
      result: [{
        artifactId: 'official-example', family: 'php', version: '8.6.0', architecture: 'x64',
        threadSafety: 'nts', lifecycle: 'unknown', available: false, officialOnly: true,
      }],
    }).mockResolvedValueOnce({
      ok: true, result: { runtimes: [], pathLease: { enabled: false, runtimeId: null }, operations: [], updatedAt: 'now' },
    });
    await expect(createTauriRuntimeService().listPhpCatalog(true)).resolves.toMatchObject([{
      version: '8.6.0', available: false, officialOnly: true,
    }]);
    expect(invokeMock).toHaveBeenNthCalledWith(1, 'refresh_php_catalog', undefined);
  });

  it('maps the native Rust catalog summary shape returned as an array', async () => {
    invokeMock.mockResolvedValueOnce({
      schema_version: '1',
      request_id: 'catalog-native-1',
      ok: true,
      result: [{
        family: 'php',
        artifactId: 'php-8.5.11-nts-x64',
        version: '8.5.11',
        architecture: 'x86_64',
        threadSafety: 'nts',
        lifecycle: 'supported',
        legacy: false,
        archival: false,
        available: true,
        installed: false,
        fileName: 'php-8.5.11-nts-Win32-vs17-x64.zip',
        sizeBytes: 36048897,
      }],
    }).mockResolvedValueOnce({
      schema_version: '1',
      request_id: 'state-native-1',
      ok: true,
      result: {
        runtimes: [],
        pathLease: { enabled: false, runtimeId: null },
        operations: [],
        updatedAt: 'now',
      },
    });

    await expect(createTauriRuntimeService().listPhpCatalog()).resolves.toMatchObject([{
      artifactId: 'php-8.5.11-nts-x64',
      family: 'php',
      version: '8.5.11',
      architecture: 'x64',
      threadSafety: 'nts',
      installed: false,
    }]);
  });

  it.each([
    ['ts', 'managed', false],
    ['nts', 'managed', true],
    ['unknown', 'managed', false],
    ['nts', 'manual', false],
    ['nts', 'detected-unmanaged', false],
  ] as const)('matches the catalog NTS build against local %s / %s', async (threadSafety, ownership, installed) => {
    invokeMock.mockResolvedValueOnce({
      schema_version: '1', request_id: 'catalog-variant', ok: true,
      result: [{
        artifactId: 'php-8.5.11-nts-x64', family: 'php', version: '8.5.11',
        architecture: 'x64', threadSafety: 'nts', lifecycle: 'supported',
      }],
    }).mockResolvedValueOnce({
      schema_version: '1', request_id: 'state-variant', ok: true,
      result: {
        runtimes: [{
          id: 'php:win:r:\\php\\php.exe', family: 'php', version: '8.5.11',
          executablePath: 'R:\\php\\php.exe', rootPath: 'R:\\php',
          architecture: 'x64', threadSafety, ownership,
          availability: ownership, activation: 'disabled', health: 'healthy',
          ini: { source: 'none', path: null }, legacy: false, diagnostics: [], lastCheckedAt: 'now',
        }],
        pathLease: { enabled: false, runtimeId: null }, operations: [], updatedAt: 'now',
      },
    });

    const artifacts = await createTauriRuntimeService().listPhpCatalog();
    expect(artifacts).toHaveLength(1);
    expect(artifacts).toMatchObject([{ installed }]);
  });

  it('exposes the approved ini source and preserves its binding through confirmation', async () => {
    const runtime = {
      id: 'php-ini-runtime', family: 'php', version: '8.5.11', executablePath: 'R:\\PHP\\php.exe', rootPath: 'R:\\PHP',
      architecture: 'x64', threadSafety: 'ts', ownership: 'manual', availability: 'manual', activation: 'disabled', health: 'healthy',
      ini: { source: 'explicit', path: 'R:\\Config\\php.ini' }, legacy: false, diagnostics: [], lastCheckedAt: 'now',
    };
    const binding = { path: 'R:\\Config\\php.ini', sha256: 'a'.repeat(64) };
    const plan = { planId: 'ini-plan', planHash: 'bound-hash', request: { actor: 'desktop-ui' }, expiresAtEpochSeconds: 9999999999, requiresConfirmation: true, backupSource: binding };
    invokeMock.mockResolvedValueOnce({ ok: true, result: { runtimes: [runtime], pathLease: { enabled: false }, operations: [], updatedAt: 'now' } })
      .mockResolvedValueOnce({ ok: true, result: plan })
      .mockResolvedValueOnce({ ok: true, result: { value: 'test-token', planId: plan.planId, planHash: plan.planHash, actor: plan.request.actor, expiresAtEpochSeconds: plan.expiresAtEpochSeconds } })
      .mockResolvedValueOnce({ ok: true, result: { runtimeId: runtime.id, sourcePath: binding.path, backupPath: 'C:\\MEnv\\backup.ini' } })
      .mockResolvedValueOnce({ ok: true, result: { runtimes: [runtime], pathLease: { enabled: false }, operations: [], updatedAt: 'now' } });
    const service = createTauriRuntimeService();
    await expect(service.planPhpIniBackup(runtime.id)).resolves.toMatchObject({ sourcePath: binding.path, sourceSha256: binding.sha256 });
    await service.applyPhpIniBackup(plan.planId);
    expect(invokeMock.mock.calls.find(([command]) => command === 'apply_php_ini_backup')?.[1]).toMatchObject({ plan: { backupSource: binding } });
  });

  it('recovers an unexpired persisted PHP install plan for explicit confirmation', async () => {
    const installDirectory = 'R:\\MEnv\\env\\php\\8.5.11';
    const plan = {
      planId: 'recovered-install-plan',
      planHash: 'recovered-hash',
      request: { actor: 'desktop-ui' },
      expiresAtEpochSeconds: 9999999999,
      requiresConfirmation: true,
      phpFiles: { installDirectory },
    };
    invokeMock.mockResolvedValueOnce({
      schema_version: '1',
      request_id: 'recovered-plan',
      ok: true,
      result: [{
        plan,
        artifact: {
          family: 'php',
          artifactId: 'php-8.5.11-nts-x64',
          version: '8.5.11',
          architecture: 'x86_64',
          threadSafety: 'nts',
          lifecycle: 'supported',
          legacy: false,
          archival: false,
          installed: false,
          available: true,
          fileName: 'php-8.5.11-nts-Win32-vs17-x64.zip',
          sizeBytes: 36048897,
        },
      }],
    });

    await expect(createTauriRuntimeService().listPhpInstallPlans()).resolves.toEqual([{
      planId: 'recovered-install-plan',
      installDirectory,
      artifact: {
        artifactId: 'php-8.5.11-nts-x64',
        family: 'php',
        version: '8.5.11',
        architecture: 'x64',
        threadSafety: 'nts',
        lifecycle: 'supported',
        legacy: false,
        archival: false,
        installed: false,
        available: true,
        fileName: 'php-8.5.11-nts-Win32-vs17-x64.zip',
        sizeBytes: 36048897,
      },
    }]);
    expect(invokeMock).toHaveBeenCalledWith('list_php_install_plans', undefined);
  });

  it('preserves catalog install error codes and keeps the plan retryable', async () => {
    const artifact = {
      artifact_id: 'php-8.5.11-nts-x64',
      runtime_family: 'php',
      version: '8.5.11',
      arch: 'x86_64',
      thread_safety: 'nts',
      lifecycle: 'supported',
      file_name: 'php-8.5.11-nts-Win32-vs17-x64.zip',
      size_bytes: 36048897,
    };
    const plan = {
      planId: 'install-plan-1',
      planHash: 'hash-1',
      request: { actor: 'desktop-ui' },
      expiresAtEpochSeconds: 9999999999,
      requiresConfirmation: true,
      phpFiles: { installDirectory: 'R:\\MEnv\\env\\php\\8.5.11' },
    };
    invokeMock
      .mockResolvedValueOnce({ schema_version: '1', request_id: 'catalog', ok: true, result: [artifact] })
      .mockResolvedValueOnce({
        schema_version: '1', request_id: 'state', ok: true,
        result: { runtimes: [], pathLease: { enabled: false, runtimeId: null }, operations: [], updatedAt: 'now' },
      })
      .mockResolvedValueOnce({ schema_version: '1', request_id: 'plan', ok: true, result: plan })
      .mockResolvedValueOnce({ schema_version: '1', request_id: 'token', ok: true, result: { value: 'token', ...plan } })
      .mockResolvedValueOnce({
        schema_version: '1', request_id: 'apply', ok: false,
        error: {
          code: 'HASH_MISMATCH',
          message: 'download SHA-256 does not match the signed catalog',
          retryable: false,
          next_actions: [],
        },
      })
      .mockResolvedValueOnce({
        schema_version: '1', request_id: 'apply-retry', ok: false,
        error: {
          code: 'HASH_MISMATCH',
          message: 'download SHA-256 does not match the signed catalog',
          retryable: false,
          next_actions: [],
        },
      });

    const service = createTauriRuntimeService();
    await expect(service.planPhpInstall('php-8.5.11-nts-x64')).resolves.toMatchObject({
      installDirectory: plan.phpFiles.installDirectory,
    });
    await expect(service.applyPhpInstall('install-plan-1')).rejects.toMatchObject({
      name: 'TauriRuntimeError',
      code: 'HASH_MISMATCH',
    } satisfies Partial<TauriRuntimeError>);
    await expect(service.applyPhpInstall('install-plan-1')).rejects.toMatchObject({
      code: 'HASH_MISMATCH',
    } satisfies Partial<TauriRuntimeError>);
  });

  it('cancels a recovered install plan and repeats cancellation through the native service', async () => {
    const plan = {
      planId: 'cancel-install-plan', planHash: 'hash', request: { actor: 'desktop-ui' },
      expiresAtEpochSeconds: 9999999999, requiresConfirmation: true,
      phpFiles: { installDirectory: 'R:\\MEnv\\env\\php\\8.5.11' },
    };
    invokeMock.mockResolvedValueOnce({ ok: true, result: [{
      plan,
      artifact: { artifactId: 'php-8.5.11-nts-x64', family: 'php', version: '8.5.11', architecture: 'x64', threadSafety: 'nts', lifecycle: 'supported' },
    }] }).mockResolvedValue({ ok: true, result: null });
    const service = createTauriRuntimeService();
    await service.listPhpInstallPlans();

    await expect(service.cancelPhpInstall(plan.planId)).resolves.toBeUndefined();
    await expect(service.applyPhpInstall(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
    await expect(service.cancelPhpInstall(plan.planId)).resolves.toBeUndefined();

    expect(invokeMock.mock.calls).toEqual([
      ['list_php_install_plans', undefined],
      ['cancel_php_install', { planId: plan.planId }],
      ['cancel_php_install', { planId: plan.planId }],
    ]);
  });

  it('refuses to expose an install plan when its approved directory is missing', async () => {
    const plan = { planId: 'pathless-plan' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: [{
      plan,
      artifact: { artifactId: 'php-8.5.11-nts-x64', family: 'php', version: '8.5.11', architecture: 'x64', threadSafety: 'nts', lifecycle: 'supported' },
    }] });
    const service = createTauriRuntimeService();
    await expect(service.listPhpInstallPlans()).rejects.toThrow('安装计划缺少目标目录');
    await expect(service.applyPhpInstall(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
    expect(invokeMock).toHaveBeenCalledTimes(1);
  });

  it('retains an install plan and native error details when cancellation fails', async () => {
    const plan = {
      planId: 'retained-install-plan', planHash: 'hash', request: { actor: 'desktop-ui' },
      expiresAtEpochSeconds: 9999999999, requiresConfirmation: true,
      phpFiles: { installDirectory: 'R:\\MEnv\\env\\php\\8.5.11' },
    };
    invokeMock.mockResolvedValueOnce({ ok: true, result: [{
      plan,
      artifact: { artifactId: 'php-8.5.11-nts-x64', family: 'php', version: '8.5.11', architecture: 'x64', threadSafety: 'nts', lifecycle: 'supported' },
    }] }).mockResolvedValueOnce({ ok: false, error: {
      code: 'OPERATION_BUSY', message: 'another operation is running', retryable: true, next_actions: [],
    } }).mockResolvedValueOnce({ ok: true, result: { value: 'token', ...plan } })
      .mockResolvedValueOnce({ ok: true, result: null })
      .mockResolvedValueOnce({ ok: true, result: {
        runtimes: [], pathLease: { enabled: false, runtimeId: null }, operations: [], updatedAt: 'now',
      } });
    const service = createTauriRuntimeService();
    await service.listPhpInstallPlans();

    await expect(service.cancelPhpInstall(plan.planId)).rejects.toMatchObject({ code: 'OPERATION_BUSY', retryable: true });
    await expect(service.applyPhpInstall(plan.planId)).resolves.toMatchObject({ runtimes: [] });
    expect(invokeMock).toHaveBeenCalledWith('apply_php_install', { plan, confirmationToken: { value: 'token', ...plan } });
  });

  it('lets the native service decide cancellation for an uncached plan', async () => {
    invokeMock.mockResolvedValue({ ok: false, error: {
      code: 'OPERATION_NOT_CANCELLABLE', message: 'install has started', retryable: false, next_actions: [],
    } });
    await expect(createTauriRuntimeService().cancelPhpInstall('uncached-plan')).rejects.toMatchObject({ code: 'OPERATION_NOT_CANCELLABLE' });
    expect(invokeMock).toHaveBeenCalledWith('cancel_php_install', { planId: 'uncached-plan' });
  });

  it('uses the operation ID for previously approved cleanup and discards a cancelled plan locally', async () => {
    const phpFiles = {
      installDirectory: 'R:\\MEnv\\env\\php\\8.5.11',
      destinationDirectory: null, iniPath: 'C:\\MEnv\\config\\php.ini',
      backupPaths: ['C:\\MEnv\\backups\\php.ini.bak'], journalPath: null, sourceIdentity: 'fixture',
      processes: [{ pid: 43, executable: 'R:\\MEnv\\env\\php\\8.5.11\\php.exe', createdAt: '123456789' }],
    };
    const phpCommands = { command: 'php85', previousDefaultId: 'runtime', defaultId: null, bindings: {} };
    const plan = { planId: 'file-plan', request: { actor: 'desktop-ui', action: 'uninstall' }, phpFiles, phpCommands };
    const token = { value: 'test-token' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: plan })
      .mockResolvedValueOnce({ ok: true, result: token })
      .mockResolvedValueOnce({ ok: false, error: {
        code: 'PHP_CLEANUP_REQUIRED', message: 'path locked', retryable: true, next_actions: ['operation'],
      } })
      .mockResolvedValueOnce({ ok: true, result: { operationId: 'operation', status: 'succeeded' } })
      .mockResolvedValueOnce({ ok: true, result: plan });
    const service = createTauriRuntimeService();

    expect(await service.planPhpFiles('uninstall', 'runtime')).toEqual({ planId: plan.planId, phpFiles, phpCommands });
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('plan_php_files', {
      action: 'uninstall', runtimeId: 'runtime', idempotencyKey: expect.any(String),
    });
    await expect(service.applyPhpFiles(plan.planId)).rejects.toMatchObject({
      code: 'PHP_CLEANUP_REQUIRED', nextActions: ['operation'],
    });
    await expect(service.retryPhpCleanup('operation')).resolves.toBeUndefined();
    expect(invokeMock).toHaveBeenNthCalledWith(2, 'issue_confirmation_token', { plan });
    expect(invokeMock).toHaveBeenNthCalledWith(3, 'apply_php_files', { plan, confirmationToken: token });
    expect(invokeMock).toHaveBeenNthCalledWith(4, 'retry_php_cleanup', { operationId: 'operation' });

    await service.planPhpFiles('uninstall', 'runtime');
    service.cancelPhpFiles(plan.planId);
    await expect(service.applyPhpFiles(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
    expect(invokeMock).toHaveBeenCalledTimes(5);
  });

  it('binds the native manual removal mode and refuses plans with a different mode or process scope', async () => {
    const phpFiles = {
      installDirectory: 'R:\\App\\Env\\php\\php8.5.11', destinationDirectory: null, iniPath: null,
      backupPaths: [], journalPath: null, sourceIdentity: 'fixture', manualRemoval: 'unregister', processes: [],
    };
    const plan = { planId: 'manual-plan', request: { actor: 'desktop-ui', action: 'uninstall', runtimeId: 'runtime' }, phpFiles };
    invokeMock.mockResolvedValueOnce({ ok: true, result: plan })
      .mockResolvedValueOnce({ ok: true, result: { ...plan, phpFiles: { ...phpFiles, processes: [{ pid: 43 }] } } })
      .mockResolvedValueOnce({ ok: true, result: plan });
    const service = createTauriRuntimeService();

    await expect(service.planPhpFiles('uninstall', 'runtime', 'delete-directory')).rejects.toThrow();
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('plan_php_files', {
      action: 'uninstall', runtimeId: 'runtime', idempotencyKey: expect.any(String), manualRemoval: 'delete-directory',
    });
    await expect(service.planPhpFiles('uninstall', 'runtime', 'unregister')).rejects.toThrow();
    await expect(service.applyPhpFiles(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
    await expect(service.planPhpFiles('uninstall', 'runtime', 'unregister')).resolves.toMatchObject({ phpFiles });
  });

  it('reads the native PHP server status for one server ID', async () => {
    invokeMock.mockResolvedValueOnce({ ok: true, result: false });
    const service = createTauriRuntimeService();
    await expect(service.getPhpServerStatus('server-1')).resolves.toBe(false);
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('php_server_status', { serverId: 'server-1' });
  });

  it('uses the native folder picker and associates opening and logs with the started server', async () => {
    const request = {
      runtimeId: 'runtime-1', docroot: 'C:\\Projects\\demo\\public', host: '127.0.0.1', port: 8000,
      name: '项目首页', allowDuplicate: true,
    };
    const server = {
      serverId: 'server-1', runtimeId: request.runtimeId, version: '8.3.14', docroot: request.docroot,
      endpoint: '127.0.0.1:8000', logPath: 'C:\\logs\\server-1.log', name: request.name, port: 8000,
      pid: 41, executablePath: 'C:\\PHP\\8.3.14\\php.exe',
    };
    invokeMock
      .mockResolvedValueOnce({ ok: true, result: request.docroot })
      .mockResolvedValueOnce({ ok: true, result: null })
      .mockResolvedValueOnce({ ok: true, result: null })
      .mockResolvedValueOnce({ ok: true, result: server })
      .mockResolvedValueOnce({ ok: true, result: server })
      .mockResolvedValueOnce({ ok: true, result: null })
      .mockResolvedValueOnce({ ok: true, result: 'development server started' });
    const service = createTauriRuntimeService();

    await expect(service.choosePhpDocroot()).resolves.toBe(request.docroot);
    await expect(service.choosePhpDocroot()).resolves.toBeNull();
    await expect(service.getCurrentPhpServer()).resolves.toBeNull();
    await expect(service.startPhpServer(request)).resolves.toEqual(server);
    await expect(service.getCurrentPhpServer()).resolves.toEqual(server);
    await expect(service.openPhpServer(server.serverId)).resolves.toBeUndefined();
    await expect(service.readPhpServerLog(server.serverId)).resolves.toBe('development server started');
    expect(invokeMock.mock.calls).toEqual([
      ['choose_php_docroot', undefined], ['choose_php_docroot', undefined],
      ['get_current_php_server', undefined], ['php_server_start', { request }], ['get_current_php_server', undefined],
      ['open_php_server', { serverId: server.serverId }],
      ['read_php_server_log', { serverId: server.serverId }],
    ]);
  });

  it('lists all active sites in native order and asks for the next available port without arguments', async () => {
    const first = {
      serverId: 'site-1', runtimeId: 'php-83', version: '8.3.14', docroot: 'C:\\Sites\\one',
      endpoint: '127.0.0.1:8001', logPath: 'C:\\logs\\site-1.log', name: 'one', port: 8001,
      pid: 41, executablePath: 'C:\\PHP\\8.3.14\\php.exe',
    };
    const second = {
      ...first, serverId: 'site-2', docroot: 'C:\\Sites\\two', endpoint: '127.0.0.1:8000',
      logPath: 'C:\\logs\\site-2.log', name: 'two', port: 8000, pid: 42,
    };
    invokeMock
      .mockResolvedValueOnce({ ok: true, result: [first, second] })
      .mockResolvedValueOnce({ ok: true, result: 8002 });
    const service = createTauriRuntimeService();

    await expect(service.listPhpServers()).resolves.toEqual([first, second]);
    await expect(service.suggestPhpServerPort()).resolves.toBe(8002);
    expect(invokeMock.mock.calls).toEqual([
      ['list_php_servers', undefined], ['suggest_php_server_port', undefined],
    ]);
  });

  it('preserves the failed startup ID for logs and passes through per-server diagnostic details', async () => {
    const diagnostics = [{
      server: 'IIS', detected: false, configPaths: [], phpReferences: [], warnings: [],
      checkedPaths: ['C:\\Windows\\System32\\inetsrv\\config\\applicationHost.config'],
      readErrors: ['访问被拒绝'],
    }];
    invokeMock
      .mockResolvedValueOnce({ ok: false, error: {
        code: 'PHP_SERVER_PORT_IN_USE', message: '该端口已被占用', retryable: true, next_actions: [], server_id: 'failed-server-1',
      } })
      .mockResolvedValueOnce({ ok: true, result: diagnostics });
    const service = createTauriRuntimeService();

    await expect(service.startPhpServer({ runtimeId: 'runtime-1', docroot: 'C:\\Projects\\demo', host: '127.0.0.1', port: 8000 }))
      .rejects.toMatchObject({ code: 'PHP_SERVER_PORT_IN_USE', serverId: 'failed-server-1' });
    await expect(service.diagnoseWebServers()).resolves.toEqual(diagnostics);
    expect(invokeMock).toHaveBeenLastCalledWith('diagnose_web_servers', undefined);
  });

  it('plans an upgrade, retains the same request on apply failure, and cancels rollback locally', async () => {
    const phpUpgrade = {
      artifactId: 'php-8.3.38-nts-x64', sourceVersion: '8.3.14', targetVersion: '8.3.38',
      targetExecutable: 'R:\\MEnv\\env\\php\\8.3.38\\php.exe', targetExists: false,
      configSource: null, configIdentity: 'config-fixture', extensions: [], externalExtensions: [],
    };
    const phpCommands = { command: 'php83', previousDefaultId: 'old', defaultId: 'new', bindings: { php: 'new', php83: 'new' } };
    const plan = { planId: 'upgrade-plan', request: { actor: 'desktop-ui', action: 'upgrade' }, phpUpgrade, phpCommands };
    const rollback = {
      planId: 'rollback-plan', request: { actor: 'desktop-ui', action: 'rollback' },
      phpUpgrade: { ...phpUpgrade, artifactId: null, sourceVersion: '8.3.38', targetVersion: '8.3.14', targetExists: true },
    };
    const token = { value: 'test-token' };
    invokeMock.mockResolvedValueOnce({ ok: true, result: plan })
      .mockResolvedValueOnce({ ok: true, result: token })
      .mockResolvedValueOnce({ ok: false, error: { code: 'OPERATION_BUSY', message: 'busy', retryable: true, next_actions: [] } })
      .mockResolvedValueOnce({ ok: true, result: token })
      .mockResolvedValueOnce({ ok: true, result: { operationId: 'operation' } })
      .mockResolvedValueOnce({ ok: true, result: rollback });

    const service = createTauriRuntimeService();
    await expect(service.planPhpUpgrade('old', phpUpgrade.artifactId, null)).resolves.toEqual({ planId: plan.planId, phpUpgrade, phpCommands });
    expect(invokeMock).toHaveBeenCalledExactlyOnceWith('plan_php_upgrade', {
      runtimeId: 'old', artifactId: phpUpgrade.artifactId, rollbackRuntimeId: null, idempotencyKey: expect.any(String),
    });
    await expect(service.applyPhpUpgrade(plan.planId)).rejects.toMatchObject({ code: 'OPERATION_BUSY' });
    await expect(service.applyPhpUpgrade(plan.planId)).resolves.toBeUndefined();
    expect(invokeMock.mock.calls.slice(1)).toEqual([
      ['issue_confirmation_token', { plan }], ['apply_php_upgrade', { plan, confirmationToken: token }],
      ['issue_confirmation_token', { plan }], ['apply_php_upgrade', { plan, confirmationToken: token }],
    ]);
    await expect(service.applyPhpUpgrade(plan.planId)).rejects.toThrow('PLAN_REQUIRED');

    await expect(service.planPhpUpgrade('new', null, 'old')).resolves.toEqual({ planId: rollback.planId, phpUpgrade: rollback.phpUpgrade });
    expect(invokeMock).toHaveBeenLastCalledWith('plan_php_upgrade', {
      runtimeId: 'new', artifactId: null, rollbackRuntimeId: 'old', idempotencyKey: expect.any(String),
    });
    service.cancelPhpUpgrade(rollback.planId);
    await expect(service.applyPhpUpgrade(rollback.planId)).rejects.toThrow('PLAN_REQUIRED');
    expect(invokeMock).toHaveBeenCalledTimes(6);
  });

  it('rejects a native upgrade plan without an impact preview', async () => {
    const plan = { planId: 'upgrade-plan', request: { actor: 'desktop-ui', action: 'upgrade' } };
    invokeMock.mockResolvedValueOnce({ ok: true, result: plan });
    const service = createTauriRuntimeService();
    await expect(service.planPhpUpgrade('old', 'php-8.3.38-nts-x64', null)).rejects.toThrow('PHP');
    await expect(service.applyPhpUpgrade(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
    expect(invokeMock).toHaveBeenCalledTimes(1);
  });

  it('exposes successful PHP lifecycle history in native order, including removed versions', () => {
    const makeOperation = (action: Parameters<typeof mapEnvironmentSnapshot>[0]['operations'][number]['action'], runtimeId: string, previousRuntimeId?: string) => ({
      action, runtimeId, ...(previousRuntimeId ? { previousRuntimeId } : {}), operationId: `${action}-${runtimeId}`,
      status: 'succeeded' as const, updatedAt: 'now',
    });
    const snapshot = mapEnvironmentSnapshot({
      runtimes: [], pathLease: { enabled: false, runtimeId: null }, updatedAt: 'now',
      operations: [
        makeOperation('install', 'old'), makeOperation('migrate', 'moved', 'old'), makeOperation('upgrade', 'new', 'moved'),
        makeOperation('enable', 'new'), { ...makeOperation('uninstall', 'moved'), status: 'failed' },
        makeOperation('rollback', 'moved', 'new'), makeOperation('uninstall', 'new'),
      ],
    });
    expect(snapshot.phpHistory).toEqual([
      { action: 'install', runtimeId: 'old' },
      { action: 'migrate', runtimeId: 'moved', previousRuntimeId: 'old' },
      { action: 'upgrade', runtimeId: 'new', previousRuntimeId: 'moved' },
      { action: 'rollback', runtimeId: 'moved', previousRuntimeId: 'new' },
      { action: 'uninstall', runtimeId: 'new' },
    ]);
    expect(snapshot.activities.map(({ title }) => title)).toContain('升级 new');
    expect(snapshot.activities.map(({ title }) => title)).toContain('回退 moved');
  });

  it.each([undefined, 'unregister' as const, 'delete-directory' as const])('maps persisted PHP cleanup (%s) without requiring a current runtime record', (manualRemoval) => {
    const phpCleanup = { installDirectory: 'R:\\MEnv\\env\\php\\8.5.11', destinationDirectory: null, ...(manualRemoval ? { manualRemoval } : {}) };
    const snapshot = mapEnvironmentSnapshot({
      runtimes: [], pathLease: { enabled: false, runtimeId: null }, updatedAt: 'now',
      operations: [{ action: 'uninstall', runtimeId: 'removed', operationId: 'cleanup', status: 'succeeded', updatedAt: 'now', phpCleanup }],
    });
    expect(snapshot.pendingPhpCleanup).toEqual([{ operationId: 'cleanup', ...phpCleanup }]);
  });

  it.each([false, true])('previews a manual PHP import and respects cancellation (%s)', async (cancelled) => {
    const plan = {
      planId: 'register-plan-1',
      planHash: 'hash-1',
      request: { actor: 'desktop-ui' },
      expiresAtEpochSeconds: 9999999999,
      requiresConfirmation: true,
    };
    const runtime = {
      id: 'php:win:d:\\tools\\php.exe',
      family: 'php',
      version: '8.5.11',
      executablePath: 'D:\\tools\\php.exe',
      rootPath: 'D:\\tools',
      architecture: 'x64',
      threadSafety: 'nts',
      ownership: 'manual',
      availability: 'manual',
      activation: 'disabled',
      health: 'healthy',
      ini: { source: 'none', path: null },
      legacy: false,
      diagnostics: [],
      lastCheckedAt: 'now',
    } as const;
    invokeMock
      .mockResolvedValueOnce({ schema_version: '1', request_id: 'register-plan', ok: true, result: { plan, runtime } })
      .mockResolvedValueOnce({ schema_version: '1', request_id: 'token', ok: true, result: { value: 'token', ...plan } })
      .mockResolvedValueOnce({
        schema_version: '1', request_id: 'register-apply', ok: true,
        result: { runtimes: [runtime], pathLease: { enabled: false, runtimeId: null }, operations: [], updatedAt: 'now' },
      });

    const service = createTauriRuntimeService();
    await expect(service.planPhpRegister('D:\\tools\\php.exe')).resolves.toMatchObject({
      planId: 'register-plan-1',
      runtime: { version: '8.5.11', architecture: 'x64', ts: 'nts', path: 'D:\\tools\\php.exe', source: 'manual', activation: 'disabled' },
    });
    if (cancelled) {
      service.cancelPhpRegister(plan.planId);
      await expect(service.applyPhpRegister(plan.planId)).rejects.toThrow('PLAN_REQUIRED');
      expect(invokeMock).toHaveBeenCalledTimes(1);
      return;
    }
    await expect(service.applyPhpRegister('register-plan-1')).resolves.toMatchObject({
      runtimes: [{ path: 'D:\\tools\\php.exe', source: 'manual', activation: 'disabled' }],
    });
    expect(invokeMock.mock.calls.map(([command]) => command)).toEqual([
      'plan_php_path_registration', 'issue_confirmation_token', 'apply_php_path_registration',
    ]);
  });
});
