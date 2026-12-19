import { describe, expect, it } from 'vitest';
import { createMockRuntimeService } from './mockRuntimeService';

describe('mock runtime service', () => {
  it('discards unused registration plans and permits detected PHP to be imported once', async () => {
    const service = createMockRuntimeService();
    const snapshot = await service.getSnapshot();
    const managed = snapshot.runtimes.find(({ source }) => source === 'managed')!;
    const detected = snapshot.runtimes.find(({ family, source }) => family === 'php' && source === 'detected-unmanaged')!;
    await expect(service.planPhpRegister(managed.path!)).rejects.toThrow('RUNTIME_ALREADY_REGISTERED');
    const stale = await service.planPhpRegister(detected.path!);
    service.cancelPhpRegister(stale.planId);
    await expect(service.applyPhpRegister(stale.planId)).rejects.toThrow('PLAN_REQUIRED');
    const plan = await service.planPhpRegister(detected.path!);
    expect(plan.runtime).toMatchObject({ version: detected.version, architecture: detected.architecture, ts: detected.ts, path: detected.path });
    await service.applyPhpRegister(plan.planId);
    await expect(service.planPhpRegister(detected.path!.toLowerCase().replaceAll('\\', '/'))).rejects.toThrow('RUNTIME_ALREADY_REGISTERED');
  });

  it('keeps a scan read-only with respect to activation', async () => {
    const service = createMockRuntimeService();
    const before = await service.getSnapshot();
    const after = await service.scan();

    expect(after.runtimes.map((runtime) => runtime.activation)).toEqual(
      before.runtimes.map((runtime) => runtime.activation),
    );
    expect(after.activities[0]?.title).toBe('环境扫描完成');
  });

  it('keeps PHP minor commands independent and clears only the default mapping when it is disabled', async () => {
    const service = createMockRuntimeService();
    const first = 'php-8.3-x64-nts';
    const second = 'php-8.2-x64-nts';
    const enable = await service.planPhpChange('enable', second);
    expect(enable.phpCommands).toMatchObject({ command: 'php82', previousDefaultId: first, defaultId: first });
    await service.applyPhpChange(enable.planId);
    const enabled = await service.getSnapshot();
    expect(enabled.pathLease).toMatchObject({ runtimeId: first, phpCommands: { php: first, php83: first, php82: second } });
    expect(enabled.runtimes.filter(({ activation }) => activation === 'active')).toHaveLength(2);

    const setDefault = await service.planPhpChange('set-default', second);
    expect(setDefault.phpCommands).toMatchObject({ previousDefaultId: first, defaultId: second });
    await service.applyPhpChange(setDefault.planId);
    const changed = await service.getSnapshot();
    expect(changed.pathLease).toMatchObject({ runtimeId: second, phpCommands: { php: second, php83: first, php82: second } });

    const disable = await service.planPhpChange('disable', second);
    expect(disable.phpCommands).toMatchObject({ previousDefaultId: second, defaultId: null });
    await service.applyPhpChange(disable.planId);
    const disabled = await service.getSnapshot();
    expect(disabled.pathLease).toEqual({ enabled: true, runtimeId: null, phpCommands: { php83: first } });
    expect(disabled.runtimes.find(({ id }) => id === 'python-3.12-x64')?.activation).toBe('disabled');
    await expect(service.planPhpChange('enable', 'python-3.12-x64')).rejects.toThrow('RUNTIME_NOT_SUPPORTED');
  });

  it('lists PHP catalog entries and keeps a downloaded version disabled', async () => {
    const service = createMockRuntimeService();
    const catalog = await service.listPhpCatalog();
    expect(catalog[0]).toMatchObject({ version: '8.6.1', architecture: 'x64', threadSafety: 'nts' });
    const artifact = catalog.find((candidate) => candidate.version === '8.4.26');
    const legacy = catalog.find((candidate) => candidate.version === '7.4.33');

    expect(artifact).toMatchObject({ family: 'php', available: true, installed: false });
    expect(legacy).toMatchObject({ family: 'php', lifecycle: 'eol', legacy: true, available: true });
    const plan = await service.planPhpInstall(artifact!.artifactId);
    expect(plan.installDirectory).toBe('R:\\MEnv\\env\\php\\8.4.26');
    const after = await service.applyPhpInstall(plan.planId);
    const runtime = after.runtimes.find((candidate) => candidate.version === '8.4.26');

    expect(runtime).toMatchObject({ availability: 'managed', activation: 'disabled', family: 'php' });
    expect(runtime?.path).toBe(plan.installDirectory + '\\php.exe');
    expect(after.runtimes.find((candidate) => candidate.activation === 'active')?.version).toBe('8.3.14');
    expect((await service.listPhpCatalog()).find((candidate) => candidate.version === '8.4.26')?.installed).toBe(true);
    const removal = await service.planPhpFiles('uninstall', runtime!.id);
    expect(removal.phpCommands).toBeUndefined();
    await service.applyPhpFiles(removal.planId);
    expect((await service.listPhpCatalog()).find((candidate) => candidate.version === '8.4.26')?.installed).toBe(false);
  });

  it('moves the directory-local ini and commands, leaving backups outside the uninstall scope', async () => {
    const service = createMockRuntimeService();
    const otherId = 'php-8.2-x64-nts';
    await service.applyPhpChange((await service.planPhpChange('enable', otherId)).planId);
    const manual = await service.planPhpRegister('D:\\PHP\\manual\\php.exe');
    await service.applyPhpRegister(manual.planId);
    const before = await service.getSnapshot();
    const active = before.runtimes[0]!;
    const external = before.runtimes.find(({ source }) => source === 'detected-unmanaged')!;
    await expect(service.planPhpFiles('uninstall', external.id)).rejects.toThrow('RUNTIME_NOT_MANAGED');
    await expect(service.planPhpFiles('uninstall', manual.runtime.id)).rejects.toThrow('RUNTIME_NOT_MANAGED');
    await expect(service.planPhpFiles('migrate', otherId)).rejects.toThrow('PHP_NOT_LEGACY');

    const saved = await service.planPhpIniSave(await service.readPhpIni(active.id), 'extension=mbstring');
    await service.applyPhpIniSave(saved.planId);
    const backup = await service.planPhpIniBackup(active.id);
    const created = await service.applyPhpIniBackup(backup.planId);
    const migrate = await service.planPhpFiles('migrate', active.id);
    expect(await service.getSnapshot()).toMatchObject({ runtimes: before.runtimes, pathLease: before.pathLease });
    expect(migrate.phpFiles.installDirectory).toBe(active.path?.replace(/\\php.exe$/i, ''));
    await service.applyPhpFiles(migrate.planId);
    const migrated = await service.getSnapshot();
    const runtime = migrated.runtimes.find(({ version }) => version === active.version)!;
    expect(runtime).toMatchObject({ path: 'R:\\MEnv\\env\\php\\8.3.14\\php.exe', activation: 'active' });
    expect(migrated.pathLease).toEqual({ enabled: true, runtimeId: runtime.id, phpCommands: { php: runtime.id, php83: runtime.id, php82: otherId } });
    const ini = await service.readPhpIni(runtime.id);
    expect(ini).toMatchObject({ path: 'R:\\MEnv\\env\\php\\8.3.14\\php.ini', content: 'extension=mbstring' });

    const uninstall = await service.planPhpFiles('uninstall', runtime.id);
    expect(uninstall.phpFiles).toMatchObject({ iniPath: ini.path, backupPaths: [] });
    expect(created.backupPath).toMatch(/backups/);
    await service.applyPhpFiles(uninstall.planId);
    const after = await service.getSnapshot();
    expect(after.runtimes).toEqual(before.runtimes.filter(({ id }) => id !== active.id));
    expect(after.pathLease).toEqual({ enabled: true, runtimeId: null, phpCommands: { php82: otherId } });
    await expect(service.readPhpIni(runtime.id)).rejects.toThrow('RUNTIME_NOT_FOUND');
  });

  it('replaces the old PHP of the same minor and moves its default binding', async () => {
    const service = createMockRuntimeService();
    const installation = await service.planPhpInstall('php-8.3.35-nts-x64');
    const installed = await service.applyPhpInstall(installation.planId);
    const next = installed.runtimes.find(({ version }) => version === '8.3.35')!;
    const change = await service.planPhpChange('enable', next.id);

    expect(change.phpCommands).toMatchObject({
      command: 'php83', replacedRuntimeId: 'php-8.3-x64-nts', defaultId: next.id,
    });
    await service.applyPhpChange(change.planId);
    const activated = await service.getSnapshot();
    expect(activated.pathLease.phpCommands).toEqual({ php: next.id, php83: next.id });
    expect(activated.runtimes.find(({ id }) => id === 'php-8.3-x64-nts')?.activation).toBe('disabled');
  });

  it('upgrades and rolls back a managed PHP without removing either installation or changing other bindings', async () => {
    const service = createMockRuntimeService();
    const old = 'php-8.3-x64-nts';
    const other = 'php-8.2-x64-nts';
    const next = 'php-8.3.38-x64-nts';
    await service.applyPhpChange((await service.planPhpChange('enable', other)).planId);
    const manual = await service.planPhpRegister('D:\\PHP\\manual\\php.exe');
    await service.applyPhpRegister(manual.planId);
    await service.applyPhpIniSave((await service.planPhpIniSave(await service.readPhpIni(old), 'extension=mbstring')).planId);
    const before = await service.getSnapshot();
    const originalIni = await service.readPhpIni(old);
    const request = { runtimeId: old, docroot: 'C:\\Projects\\shop', host: '127.0.0.1', port: 8000 };
    const originalSite = await service.startPhpServer(request);

    const upgrade = await service.planPhpUpgrade(old, 'php-8.3.38-nts-x64', null);
    expect(upgrade.phpUpgrade).toMatchObject({ sourceVersion: '8.3.14', targetVersion: '8.3.38', targetExists: false, extensions: ['mbstring'], configSource: originalIni.path });
    expect(upgrade.phpCommands).toMatchObject({ command: 'php83', previousDefaultId: old, defaultId: next });
    expect(await service.getSnapshot()).toEqual(before);
    await service.applyPhpUpgrade(upgrade.planId);
    const upgraded = await service.getSnapshot();
    expect(upgraded.pathLease.phpCommands).toEqual({ php: next, php83: next, php82: other });
    expect(upgraded.runtimes.find(({ id }) => id === old)?.activation).toBe('disabled');
    expect(upgraded.runtimes.find(({ id }) => id === next)?.activation).toBe('active');
    expect(upgraded.runtimes.filter(({ id }) => id !== old && id !== next)).toEqual(before.runtimes.filter(({ id }) => id !== old));
    expect(await service.readPhpIni(next)).toMatchObject({ content: originalIni.content });
    expect(await service.readPhpIni(old)).toEqual(originalIni);
    const upgradedSite = await service.startPhpServer({ ...request, runtimeId: next, port: 8001 });
    expect(upgradedSite.version).toBe('8.3.38');

    const rollback = await service.planPhpUpgrade(next, null, old);
    expect(rollback.phpUpgrade).toMatchObject({ sourceVersion: '8.3.38', targetVersion: '8.3.14', targetExists: true, configSource: originalIni.path });
    await service.applyPhpUpgrade(rollback.planId);
    const restored = await service.getSnapshot();
    expect(restored.pathLease).toEqual(before.pathLease);
    expect(restored.runtimes.find(({ id }) => id === next)?.activation).toBe('disabled');
    expect(restored.phpHistory).toEqual([
      { action: 'upgrade', runtimeId: next, previousRuntimeId: old }, { action: 'rollback', runtimeId: old, previousRuntimeId: next },
    ]);
    await expect(service.listPhpServers()).resolves.toEqual([originalSite, upgradedSite]);
  });

  it('reuses preinstalled target configuration and keeps a disabled source disabled', async () => {
    const service = createMockRuntimeService();
    const old = 'php-8.2-x64-nts';
    const next = 'php-8.2.37-x64-nts';
    const artifactId = 'php-8.2.37-nts-x64';
    await service.applyPhpInstall((await service.planPhpInstall(artifactId)).planId);
    await service.applyPhpIniSave((await service.planPhpIniSave(await service.readPhpIni(next), 'zend_extension=opcache')).planId);
    const before = await service.getSnapshot();
    const targetIni = await service.readPhpIni(next);
    await expect(service.planPhpUpgrade(next, null, old)).rejects.toThrow();

    const upgrade = await service.planPhpUpgrade(old, artifactId, null);
    expect(upgrade.phpUpgrade).toMatchObject({ targetExists: true, configSource: targetIni.path, extensions: ['opcache'] });
    expect(upgrade.phpCommands).toBeUndefined();
    await service.applyPhpIniSave((await service.planPhpIniSave(targetIni, 'memory_limit=256M')).planId);
    await expect(service.applyPhpUpgrade(upgrade.planId)).rejects.toThrow('STATE_CHANGED');
    await service.applyPhpUpgrade((await service.planPhpUpgrade(old, artifactId, null)).planId);
    const after = await service.getSnapshot();
    expect(after.pathLease).toEqual(before.pathLease);
    expect(after.runtimes.find(({ id }) => id === next)?.activation).toBe('disabled');
    expect(await service.readPhpIni(next)).toMatchObject({ content: 'memory_limit=256M', path: targetIni.path });

    const oldIni = await service.readPhpIni(old);
    const { path, sha256 } = oldIni.legacy!;
    const resolveIni = await service.planPhpIniSave(oldIni, oldIni.content, {
      externalConfirmed: false, legacy: { path, sha256 },
    });
    await service.applyPhpIniSave(resolveIni.planId);
    const removals = await service.planPhpFiles('uninstall', old);
    await service.applyPhpFiles(removals.planId);
    await expect(service.planPhpUpgrade(next, null, old)).rejects.toThrow();
    expect((await service.getSnapshot()).phpHistory?.at(-1)).toEqual({ action: 'uninstall', runtimeId: old });
  });

  it('tracks a moved rollback target and refuses a different installation at the same path', async () => {
    const service = createMockRuntimeService();
    const old = 'php-8.3-x64-nts';
    const next = 'php-8.3.38-x64-nts';
    await service.applyPhpUpgrade((await service.planPhpUpgrade(old, 'php-8.3.38-nts-x64', null)).planId);
    await service.applyPhpFiles((await service.planPhpFiles('migrate', old)).planId);
    const moved = 'php-8.3.14-x64-nts';
    await expect(service.planPhpUpgrade(next, null, moved)).resolves.toMatchObject({ phpUpgrade: {
      targetVersion: '8.3.14', targetExecutable: 'R:\\MEnv\\env\\php\\8.3.14\\php.exe',
    } });

    const prior = 'php-8.3.35-x64-nts';
    const artifact = 'php-8.3.35-nts-x64';
    await service.applyPhpInstall((await service.planPhpInstall(artifact)).planId);
    await service.applyPhpChange((await service.planPhpChange('enable', prior)).planId);
    await service.applyPhpUpgrade((await service.planPhpUpgrade(prior, 'php-8.3.38-nts-x64', null)).planId);
    await service.applyPhpFiles((await service.planPhpFiles('uninstall', prior)).planId);
    await service.applyPhpInstall((await service.planPhpInstall(artifact)).planId);
    await expect(service.planPhpUpgrade(next, null, prior)).rejects.toThrow('PHP_ROLLBACK_UNAVAILABLE');
  });

  it('rejects manual, unsigned, older signed choices and other branches, and cancels a pending upgrade', async () => {
    const service = createMockRuntimeService();
    const old = 'php-8.3-x64-nts';
    const manual = await service.planPhpRegister('D:\\PHP\\manual\\php.exe');
    await service.applyPhpRegister(manual.planId);
    const before = await service.getSnapshot();
    await expect(service.planPhpUpgrade(manual.runtime.id, 'php-8.3.38-nts-x64', null)).rejects.toThrow('RUNTIME_NOT_MANAGED');
    await expect(service.planPhpUpgrade(old, 'official-php-8.3.99-nts-x64', null)).rejects.toThrow('CATALOG_ARTIFACT_NOT_FOUND');
    await expect(service.planPhpUpgrade(old, 'php-8.4.29-nts-x64', null)).rejects.toThrow();
    await expect(service.planPhpUpgrade(old, 'php-8.3.35-nts-x64', null)).rejects.toThrow();
    const upgrade = await service.planPhpUpgrade(old, 'php-8.3.38-nts-x64', null);
    expect(upgrade.phpUpgrade.configIdentity).toBeTruthy();
    service.cancelPhpUpgrade(upgrade.planId);
    await expect(service.applyPhpUpgrade(upgrade.planId)).rejects.toThrow('PLAN_REQUIRED');
    expect(await service.getSnapshot()).toEqual(before);
  });

  it('lists only the matching PHP processes and keeps them running until the uninstall is applied', async () => {
    const service = createMockRuntimeService();
    const { runtimes: [target, other] } = await service.getSnapshot();
    const start = (runtimeId: string, port: number, docroot = 'C:\\Projects\\demo') => service.startPhpServer({
      runtimeId, docroot, host: '127.0.0.1', port,
    });
    const targetServer = await start(target!.id, 8000);
    const otherServer = await start(other!.id, 8001);

    const cancelled = await service.planPhpFiles('uninstall', target!.id);
    expect(cancelled.phpFiles.processes).toEqual([
      { pid: targetServer.pid, executable: 'php.exe', createdAt: expect.stringMatching(/^\d+$/) },
    ]);
    service.cancelPhpFiles(cancelled.planId);
    await expect(service.applyPhpFiles(cancelled.planId)).rejects.toThrow('PLAN_REQUIRED');
    await expect(service.getPhpServerStatus(targetServer.serverId)).resolves.toBe(true);

    const stale = await service.planPhpFiles('uninstall', target!.id);
    const nextServer = await start(target!.id, 8002, 'C:\\Projects\\another');
    await expect(service.applyPhpFiles(stale.planId)).rejects.toMatchObject({ code: 'PLAN_STALE' });
    await expect(service.getPhpServerStatus(targetServer.serverId)).resolves.toBe(true);
    await expect(service.getPhpServerStatus(nextServer.serverId)).resolves.toBe(true);

    const confirmed = await service.planPhpFiles('uninstall', target!.id);
    expect(confirmed.phpFiles.processes?.map(({ pid }) => pid)).toEqual([targetServer.pid, nextServer.pid]);
    await service.applyPhpFiles(confirmed.planId);
    await expect(service.getPhpServerStatus(targetServer.serverId)).resolves.toBe(false);
    await expect(service.getPhpServerStatus(nextServer.serverId)).resolves.toBe(false);
    await expect(service.getPhpServerStatus(otherServer.serverId)).resolves.toBe(true);
    await expect(service.listPhpServers()).resolves.toEqual([otherServer]);
    await expect(service.readPhpServerLog(targetServer.serverId)).resolves.toMatch(/停止/);
  });

  it('unregisters manual PHP while the external runtime and its server remain discoverable', async () => {
    const service = createMockRuntimeService();
    const path = 'R:\\App\\Env\\php\\php8.5.11\\php.exe';
    const registration = await service.planPhpRegister(path);
    await service.applyPhpRegister(registration.planId);
    const { id } = registration.runtime;
    await service.applyPhpChange((await service.planPhpChange('enable', id)).planId);
    await service.applyPhpChange((await service.planPhpChange('set-default', id)).planId);
    const ini = await service.readPhpIni(id);
    expect(ini).toMatchObject({ path: null, content: '', targetPath: 'R:\\App\\Env\\php\\php8.5.11\\php.ini' });
    await expect(service.planPhpIniSave(ini, 'extension=mbstring')).rejects.toThrow();
    const options = { externalConfirmed: true, legacy: null };
    const save = await service.planPhpIniSave(ini, 'extension=mbstring', options);
    await expect(service.applyPhpIniSave(save.planId)).resolves.toMatchObject({ path: ini.targetPath, backupPath: null });
    const backup = await service.applyPhpIniBackup((await service.planPhpIniBackup(id)).planId);
    expect(backup.sourcePath).toBe(ini.targetPath);
    const request = { runtimeId: id, host: '127.0.0.1' };
    const server = await service.startPhpServer({ ...request, docroot: 'C:\\Projects\\demo', port: 8000 });
    const second = await service.startPhpServer({ ...request, docroot: 'C:\\Projects\\shop', port: 8001 });

    const plan = await service.planPhpFiles('uninstall', id, 'unregister');
    expect(plan.phpFiles).toMatchObject({ manualRemoval: 'unregister', processes: [], iniPath: null, backupPaths: [] });
    expect(plan.phpCommands).toMatchObject({ command: 'php85', previousDefaultId: id, defaultId: null });
    await service.applyPhpFiles(plan.planId);
    await expect(service.getPhpServerStatus(server.serverId)).resolves.toBe(true);
    await expect(service.getCurrentPhpServer()).resolves.toEqual(server);
    await expect(service.listPhpServers()).resolves.toEqual([server, second]);
    expect((await service.getSnapshot()).runtimes.find((runtime) => runtime.path === path)).toBeUndefined();
    expect((await service.getSnapshot()).pathLease).toMatchObject({ enabled: true, runtimeId: null, phpCommands: { php83: 'php-8.3-x64-nts' } });

    const detected = (await service.scan()).runtimes.find((runtime) => runtime.path === path);
    expect(detected).toMatchObject({ source: 'detected-unmanaged', availability: 'detected-unmanaged', activation: 'disabled' });
    await expect(service.planPhpFiles('uninstall', detected!.id, 'delete-directory')).rejects.toThrow('RUNTIME_NOT_MANAGED');
    await service.applyPhpRegister((await service.planPhpRegister(path)).planId);
    const registeredAgain = (await service.getSnapshot()).runtimes.find((runtime) => runtime.path === path);
    expect(registeredAgain).toMatchObject({ id, source: 'manual', availability: 'manual' });
    const removal = await service.planPhpFiles('uninstall', id, 'delete-directory');
    expect(removal.phpFiles.processes?.map(({ pid }) => pid)).toEqual([server.pid, second.pid]);
    expect(removal.phpFiles).toMatchObject({ iniPath: ini.targetPath, backupPaths: [] });
    await expect(service.readPhpIni(id)).resolves.toMatchObject({ path: ini.targetPath, content: 'extension=mbstring' });
  });

  it('deletes only a manually registered external runtime and the processes in its current plan', async () => {
    const service = createMockRuntimeService();
    const path = 'R:\\App\\Env\\php\\php8.5.11\\php.exe';
    const registration = await service.planPhpRegister(path);
    await service.applyPhpRegister(registration.planId);
    const { id } = registration.runtime;
    const start = (runtimeId: string, port: number) => service.startPhpServer({ runtimeId, docroot: 'C:\\Projects\\demo', host: '127.0.0.1', port });
    const other = await start('php-8.3-x64-nts', 8001);
    const stale = await service.planPhpFiles('uninstall', id, 'delete-directory');
    const target = await start(id, 8000);
    await expect(service.applyPhpFiles(stale.planId)).rejects.toMatchObject({ code: 'PLAN_STALE' });
    await expect(service.getPhpServerStatus(target.serverId)).resolves.toBe(true);

    const deletion = await service.planPhpFiles('uninstall', id, 'delete-directory');
    expect(deletion.phpFiles).toMatchObject({ manualRemoval: 'delete-directory', installDirectory: 'R:\\App\\Env\\php\\php8.5.11', processes: [expect.objectContaining({ pid: expect.any(Number) })] });
    await service.applyPhpFiles(deletion.planId);
    await expect(service.getPhpServerStatus(target.serverId)).resolves.toBe(false);
    await expect(service.getPhpServerStatus(other.serverId)).resolves.toBe(true);
    expect((await service.scan()).runtimes.find((runtime) => runtime.path === path)).toBeUndefined();
  });

  it('simulates a loopback service by ID and releases its port on stop', async () => {
    const service = createMockRuntimeService();
    const docroot = await service.choosePhpDocroot();
    expect(docroot).toBe('C:\\Projects\\demo\\public');
    const request = { runtimeId: 'php-8.3-x64-nts', docroot: docroot!, host: '127.0.0.1', port: 8000 };
    await expect(service.getCurrentPhpServer()).resolves.toBeNull();
    const server = await service.startPhpServer(request);

    expect(server).toMatchObject({ version: '8.3.14', endpoint: '127.0.0.1:8000', docroot });
    await expect(service.getCurrentPhpServer()).resolves.toEqual(server);
    await expect(service.startPhpServer({ ...request, runtimeId: 'php-8.2-x64-nts' }))
      .rejects.toMatchObject({ code: 'PHP_SERVER_PORT_IN_USE' });
    await expect(service.openPhpServer(server.serverId)).resolves.toBeUndefined();
    await expect(service.readPhpServerLog(server.serverId)).resolves.toMatch(/模拟.*打开/);
    await service.stopPhpServer(server.serverId);
    await expect(service.getCurrentPhpServer()).resolves.toBeNull();
    await expect(service.openPhpServer(server.serverId)).rejects.toMatchObject({ code: 'PHP_SERVER_NOT_RUNNING' });
    await expect(service.readPhpServerLog(server.serverId)).resolves.toMatch(/模拟.*停止/);
    const next = await service.startPhpServer(request);
    expect(next.logPath).not.toBe(server.logPath);
    await expect(service.readPhpServerLog(next.serverId)).resolves.not.toMatch(/停止/);
  });

  it('lists sites in startup order, uses separate ports and logs, and permits explicit duplicates', async () => {
    const service = createMockRuntimeService();
    const request = { runtimeId: 'php-8.3-x64-nts', docroot: 'C:\\Projects\\demo\\public', host: 'localhost', port: 8001 };
    const executablePath = (await service.getSnapshot()).runtimes.find(({ id }) => id === request.runtimeId)?.path;
    await expect(service.listPhpServers()).resolves.toEqual([]);
    await expect(service.suggestPhpServerPort()).resolves.toBe(8000);

    const first = await service.startPhpServer(request);
    expect(first).toMatchObject({ name: 'demo', pid: expect.any(Number), executablePath, port: 8001, endpoint: '127.0.0.1:8001' });
    const second = await service.startPhpServer({ ...request, docroot: 'C:\\Projects\\shop\\web', port: 8000, name: ' 商城 ' });
    expect(second.name).toBe('商城');
    const duplicate = { ...request, docroot: 'c:/PROJECTS/DEMO/public/', port: 8002 };
    await expect(service.suggestPhpServerPort()).resolves.toBe(8002);
    await expect(service.startPhpServer(duplicate)).rejects.toMatchObject({
      code: 'PHP_SITE_ALREADY_RUNNING', serverId: first.serverId, message: expect.stringContaining(first.endpoint),
    });
    const third = await service.startPhpServer({ ...duplicate, runtimeId: 'php-8.2-x64-nts' });
    await expect(service.startPhpServer({ ...duplicate, allowDuplicate: true })).rejects.toMatchObject({ code: 'PHP_SERVER_PORT_IN_USE' });
    const fourth = await service.startPhpServer({ ...duplicate, port: 8003, allowDuplicate: true });

    await expect(service.listPhpServers()).resolves.toEqual([first, second, third, fourth]);
    await expect(service.getCurrentPhpServer()).resolves.toEqual(first);
    await service.openPhpServer(second.serverId);
    await service.stopPhpServer(first.serverId);
    await expect(service.listPhpServers()).resolves.toEqual([second, third, fourth]);
    await expect(service.getCurrentPhpServer()).resolves.toEqual(second);
    await expect(service.suggestPhpServerPort()).resolves.toBe(8001);
    await expect(service.openPhpServer(first.serverId)).rejects.toMatchObject({ code: 'PHP_SERVER_NOT_RUNNING' });
    await expect(service.readPhpServerLog(first.serverId)).resolves.toMatch(/停止/);
    await expect(service.readPhpServerLog(second.serverId)).resolves.toMatch(/打开/);
    await expect(service.readPhpServerLog(second.serverId)).resolves.not.toMatch(/停止/);
    await expect(service.readPhpServerLog(fourth.serverId)).resolves.not.toMatch(/打开|停止/);
  });

  it('blocks migration at planning and apply while any site uses the PHP executable', async () => {
    const service = createMockRuntimeService();
    const runtimeId = 'php-8.3-x64-nts';
    const request = { docroot: 'C:\\Projects\\site', host: '127.0.0.1' };
    const other = await service.startPhpServer({ ...request, runtimeId: 'php-8.2-x64-nts', port: 8000 });
    const plan = await service.planPhpFiles('migrate', runtimeId);
    const first = await service.startPhpServer({ ...request, runtimeId, port: 8001 });
    const second = await service.startPhpServer({ ...request, docroot: 'C:\\Projects\\shop', runtimeId, port: 8002 });
    await expect(service.applyPhpFiles(plan.planId)).rejects.toMatchObject({
      code: 'PLATFORM_ERROR', message: expect.stringMatching(/site.*8001.*shop.*8002/),
    });
    await service.stopPhpServer(first.serverId);
    await expect(service.planPhpFiles('migrate', runtimeId)).rejects.toMatchObject({
      code: 'PLATFORM_ERROR', message: expect.stringContaining('8002'),
    });
    await service.stopPhpServer(second.serverId);
    await expect(service.planPhpFiles('migrate', runtimeId)).resolves.toMatchObject({ planId: expect.any(String) });
    await expect(service.listPhpServers()).resolves.toEqual([other]);
  });

  it('inspects Laravel projects and keeps the running project separate from saved changes', async () => {
    const service = createMockRuntimeService();
    const projectRoot = 'C:\\Projects\\laravel-demo';
    const runtimeId = 'php-8.3-x64-nts';
    const iniPath = await service.choosePhpSiteIni();
    const input = {
      projectRoot, runDirectory: null, runtimeId, port: 8000, excludeSiteId: null,
      serverMode: 'auto', iniMode: 'custom', iniPath,
    } as const;
    const inspection = await service.inspectPhpSiteProject(input);
    expect(inspection).toMatchObject({
      framework: 'laravel', runDirectory: 'public', docroot: projectRoot + '\\public',
      composerReady: true, phpCompatible: true, blockers: [], iniProblem: null,
    });
    await expect(service.inspectPhpSiteProject({ ...input, runtimeId: 'php-8.2-x64-nts', iniMode: 'version', iniPath: null }))
      .resolves.toMatchObject({ versionIniExists: true, versionIniPath: 'R:\\MEnv\\env\\php\\8.2.26\\php.ini', iniProblem: null });
    const project = {
      projectRoot, runDirectory: inspection.runDirectory, framework: inspection.framework,
      serverMode: input.serverMode, iniMode: input.iniMode, iniPath,
    };
    const draft = {
      id: null, runtimeId, name: 'Laravel', port: 8000, allowDuplicate: false,
      docroot: inspection.docroot, project,
    };
    const plan = await service.planPhpSite(draft, null);
    await service.applyPhpSite(plan.planId);
    const running = await service.startSavedPhpSite(plan.site.id);
    expect(running.project).toEqual(project);
    const edited = await service.planPhpSite({
      ...draft, id: plan.site.id, project: { ...project, serverMode: 'php', iniMode: 'minimal', iniPath: null },
    }, plan.site.id);
    await service.applyPhpSite(edited.planId);
    expect((await service.listPhpSites())[0]?.project).toMatchObject({ serverMode: 'php', iniMode: 'minimal', iniPath: null });
    expect((await service.listPhpServers())[0]?.project).toEqual(running.project);
  });

  it('uses the same project, ini and browser port rules for preview and mutation', async () => {
    const service = createMockRuntimeService();
    const registration = await service.planPhpRegister('D:\\PHP\\php-7.4.33\\php.exe');
    await service.applyPhpRegister(registration.planId);
    const input = {
      projectRoot: 'C:\\Projects\\laravel-missing-vendor', runDirectory: 'public',
      runtimeId: registration.runtime.id, port: 6000, excludeSiteId: null,
      serverMode: 'auto', iniMode: 'version', iniPath: null,
    } as const;
    const inspection = await service.inspectPhpSiteProject(input);
    expect(inspection).toMatchObject({ composerReady: false, phpCompatible: false, versionIniExists: false });
    expect(inspection.blockers.join(' ')).toMatch(/Composer/);
    expect(inspection.portProblem).toMatch(/6000/);
    expect(inspection.iniProblem).toMatch(/php.ini/);
    const draft = {
      id: null, name: 'Demo', runtimeId: input.runtimeId, port: 8000,
      docroot: inspection.docroot, allowDuplicate: false,
      project: {
        projectRoot: input.projectRoot, runDirectory: input.runDirectory, framework: inspection.framework,
        serverMode: input.serverMode, iniMode: 'minimal', iniPath: null,
      } as const,
    };
    await expect(service.planPhpSite({ ...draft, port: 6000 }, null)).rejects.toThrow(/6000/);
    await expect(service.planPhpSite({ ...draft, project: { ...draft.project, iniMode: 'version' } }, null)).rejects.toThrow(/php.ini/);
    await expect(service.planPhpSite({ ...draft, project: { ...draft.project, framework: 'unknown' } }, null)).rejects.toThrow(/框架/);
    await expect(service.planPhpSite({ ...draft, project: { ...draft.project, runDirectory: '../escape' } }, null)).rejects.toThrow(/相对子目录/);
    await expect(service.inspectPhpSiteProject({ ...input, runDirectory: '.' })).rejects.toThrow(/公开运行目录/);
    await expect(service.planPhpSite({
      ...draft, docroot: input.projectRoot + '\\vendor', project: { ...draft.project, runDirectory: 'vendor' },
    }, null)).rejects.toThrow(/受保护/);
    await expect(service.planPhpSite({
      ...draft, project: { ...draft.project, iniMode: 'custom', iniPath: inspection.docroot + '\\site.ini' },
    }, null)).rejects.toThrow(/运行目录之外/);
    const plan = await service.planPhpSite(draft, null);
    await service.applyPhpSite(plan.planId);
    await expect(service.startSavedPhpSite(plan.site.id)).rejects.toThrow(/Composer/);
    const savedInspection = await service.inspectPhpSiteProject({
      ...input, port: draft.port, iniMode: 'minimal', excludeSiteId: plan.site.id,
    });
    await expect(service.listPhpSites()).resolves.toEqual([{ ...plan.site, problem: savedInspection.blockers.join(' ') }]);
    const renamed = await service.planPhpSite({ ...draft, id: plan.site.id, name: '等待依赖' }, plan.site.id);
    await service.applyPhpSite(renamed.planId);
    await service.applyPhpSite((await service.planPhpSite(null, plan.site.id)).planId);
    await expect(service.listPhpSites()).resolves.toEqual([]);
    await expect(service.startPhpServer({
      runtimeId: input.runtimeId, docroot: 'C:\\Projects\\plain', port: 10080, host: '127.0.0.1',
    })).rejects.toThrow(/10080/);
  });

  it('lists unsupported ports and ini problems on existing preview sites without blocking edits or removal', async () => {
    const service = createMockRuntimeService();
    const draft = {
      id: null, runtimeId: 'php-8.3-x64-nts', docroot: 'D:\\App\\demo', name: '旧网站', port: 8000, allowDuplicate: false,
    };
    const { site } = await service.planPhpSite(draft, null);
    const legacy = { ...site, port: 6000 };
    const brokenIni = {
      ...site, id: 'other', port: 8001, docroot: 'D:\\App\\other',
      project: {
        projectRoot: 'D:\\App\\other', framework: 'php', runDirectory: '.', serverMode: 'auto', iniMode: 'version', iniPath: null,
      } as const,
    };
    const restored = createMockRuntimeService({
      getItem: () => JSON.stringify([legacy, brokenIni]),
      setItem: () => {},
    });
    const report = await restored.inspectPhpSiteProject({
      ...brokenIni.project, runtimeId: brokenIni.runtimeId, port: brokenIni.port, excludeSiteId: brokenIni.id,
    });
    await expect(restored.listPhpSites()).resolves.toEqual([
      { ...legacy, problem: expect.stringMatching(/6000/) },
      { ...brokenIni, problem: report.iniProblem, canDiagnose: true },
    ]);
    const fixed = await restored.planPhpSite({ ...draft, id: legacy.id }, legacy.id);
    await restored.applyPhpSite(fixed.planId);
    await restored.applyPhpSite((await restored.planPhpSite(null, brokenIni.id)).planId);
    await expect(restored.listPhpSites()).resolves.toEqual([fixed.site]);
  });

  it('diagnoses only the approved website instance and preserves legacy modes and site settings', async () => {
    const runtimeId = 'php-8.3-x64-nts';
    const draft = {
      id: null, runtimeId, name: '旧站点', docroot: 'D:\\Sites\\demo', port: 8000, allowDuplicate: false,
    };
    const { site } = await createMockRuntimeService().planPhpSite(draft, null);
    const project = {
      projectRoot: site.docroot, runDirectory: '.', framework: 'php', serverMode: 'php', iniMode: 'version', iniPath: null,
    } as const;
    const missing = { ...site, project };
    const blocked = {
      ...missing, id: 'blocked', port: 8001, docroot: 'D:\\Sites\\laravel-missing-vendor\\public',
      project: { ...project, projectRoot: 'D:\\Sites\\laravel-missing-vendor', runDirectory: 'public', framework: 'laravel' },
    };
    const plain = { ...site, id: 'plain', port: 8002 };
    const minimal = { ...site, id: 'minimal', port: 8003, project: { ...project, iniMode: 'minimal' as const } };
    const exposedDocroot = 'D:\\Sites\\exposed';
    const exposed = {
      ...site, id: 'exposed', port: 8004, docroot: exposedDocroot,
      project: { ...project, projectRoot: exposedDocroot, iniMode: 'custom', iniPath: exposedDocroot + '\\site.ini' },
    };
    const unbound = { ...missing, id: 'unbound', port: 8005, bindingRemoved: true };
    const fixture = [missing, blocked, plain, minimal, exposed, unbound];
    const service = createMockRuntimeService({ getItem: () => JSON.stringify(fixture), setItem: () => {} });
    const versionIni = await service.readPhpIni(runtimeId);
    expect((await service.listPhpSites()).filter(({ canDiagnose }) => canDiagnose).map(({ id }) => id)).toEqual([missing.id]);
    await expect(service.startSavedPhpSite(missing.id)).rejects.toThrow(/php.ini/);
    await expect(service.diagnosePhpSite(blocked.id, null)).rejects.toThrow(/Composer/);
    await expect(service.diagnosePhpSite(exposed.id, null)).rejects.toThrow(/运行目录之外/);
    await expect(service.diagnosePhpSite(unbound.id, null)).rejects.toMatchObject({ code: 'PHP_SITE_BINDING_UNAVAILABLE' });
    const plainServer = await service.startSavedPhpSite(plain.id);
    const minimalServer = await service.startSavedPhpSite(minimal.id);
    expect(plainServer.diagnostic).toBeUndefined();
    expect(minimalServer.diagnostic).toBeUndefined();
    expect(minimalServer.project).toEqual(minimal.project);
    await expect(service.diagnosePhpSite(plain.id, plainServer.serverId)).rejects.toMatchObject({ code: 'INVALID_PATH' });
    await expect(service.diagnosePhpSite(minimal.id, minimalServer.serverId)).rejects.toMatchObject({ code: 'INVALID_PATH' });

    await expect(service.diagnosePhpSite(missing.id, plainServer.serverId)).rejects.toMatchObject({ code: 'PLAN_STALE' });
    const diagnostic = await service.diagnosePhpSite(missing.id, null);
    expect(diagnostic).toMatchObject({ siteId: missing.id, diagnostic: true, project });
    await expect(service.diagnosePhpSite(missing.id, null)).rejects.toMatchObject({ code: 'PLAN_STALE' });
    await expect(service.diagnosePhpSite(missing.id, diagnostic.serverId)).rejects.toMatchObject({ code: 'PLAN_STALE' });
    expect((await service.listPhpSites()).find(({ id }) => id === missing.id)?.canDiagnose).toBe(true);
    expect(await service.readPhpIni(runtimeId)).toEqual(versionIni);
    await service.stopPhpServer(diagnostic.serverId);

    await service.applyPhpIniSave((await service.planPhpIniSave(versionIni, 'memory_limit=128M')).planId);
    expect((await service.listPhpSites()).find(({ id }) => id === missing.id)).toMatchObject({ ...missing, canDiagnose: true });
    const original = await service.startSavedPhpSite(missing.id);
    const replacement = await service.diagnosePhpSite(missing.id, original.serverId);
    expect(replacement).toMatchObject({ siteId: missing.id, diagnostic: true, project });
    expect(await service.listPhpServers()).toEqual([plainServer, minimalServer, replacement]);
    await service.stopPhpServer(replacement.serverId);
    expect((await service.startSavedPhpSite(missing.id)).diagnostic).toBeUndefined();
  });

  it('rejects paths inside sensitive directory trees and allows ordinary App folders', async () => {
    const service = createMockRuntimeService();
    const input = {
      projectRoot: 'D:\\App\\project', runDirectory: '.', runtimeId: 'php-8.3-x64-nts', port: 8000,
      excludeSiteId: null, serverMode: 'auto', iniMode: 'minimal', iniPath: null,
    } as const;
    for (const ancestor of ['.git', 'vendor', 'NODE_MODULES', '.svn', '.hg', '.CXSZN_MENV']) {
      const projectRoot = 'D:\\App\\' + ancestor + '\\project';
      await expect(service.inspectPhpSiteProject({ ...input, projectRoot })).rejects.toThrow(/受保护/);
      await expect(service.startPhpServer({
        runtimeId: input.runtimeId, docroot: projectRoot, host: '127.0.0.1', port: 8000,
      })).rejects.toThrow(/受保护/);
    }
    await expect(service.inspectPhpSiteProject(input)).resolves.toMatchObject({ projectRoot: input.projectRoot });
  });

  it('rejects independent ini paths inside the client or data directories', async () => {
    const service = createMockRuntimeService();
    const input = {
      projectRoot: 'D:\\App\\project', runDirectory: '.', runtimeId: 'php-8.3-x64-nts', port: 8000,
      excludeSiteId: null, serverMode: 'auto', iniMode: 'custom',
    } as const;
    for (const iniPath of ['R:\\MEnv\\site.ini', 'C:\\Users\\Developer\\AppData\\Local\\cxszn-menv\\config\\site.ini']) {
      await expect(service.inspectPhpSiteProject({ ...input, iniPath }))
        .resolves.toMatchObject({ iniProblem: expect.stringMatching(/客户端和 MEnv 数据目录之外/) });
    }
  });

  it('rechecks independent ini exposure when a site starts after planning', async () => {
    const service = createMockRuntimeService();
    const runtimeId = 'php-8.3-x64-nts';
    const projectRoot = 'C:\\Projects\\demo';
    const iniPath = 'C:\\Projects\\other\\site.ini';
    const plan = await service.planPhpSite({
      id: null, name: 'Demo', runtimeId, port: 8000, docroot: projectRoot, allowDuplicate: false,
      project: { projectRoot, framework: 'php', runDirectory: '.', serverMode: 'php', iniMode: 'custom', iniPath },
    }, null);
    const running = await service.startPhpServer({
      runtimeId, docroot: 'C:\\Projects\\other', host: '127.0.0.1', port: 8001,
    });
    await expect(service.applyPhpSite(plan.planId)).rejects.toThrow(/运行目录之外/);
    await expect(service.listPhpSites()).resolves.toEqual([]);
    await service.stopPhpServer(running.serverId);
    await service.applyPhpSite(plan.planId);
    await expect(service.startPhpServer({
      runtimeId, docroot: 'C:\\Projects\\other', host: '127.0.0.1', port: 8001,
    })).rejects.toThrow(/运行目录包含/);
  });

  it('persists stopped sites across preview refresh and reserves their ports', async () => {
    const preview = new Map<string, string>();
    const storage = { getItem: (key: string) => preview.get(key) ?? null, setItem: preview.set.bind(preview) };
    const service = createMockRuntimeService(storage);
    const draft = {
      id: null, runtimeId: 'php-7.4-x64-ts', name: '旧版本网站', docroot: 'D:\\Projects\\demo\\public', port: 8000, allowDuplicate: false,
    };
    const plan = await service.planPhpSite(draft, null);
    expect(plan.site).toMatchObject({ version: '7.4.33', executablePath: 'D:\\DevTools\\php-7.4.33\\php.exe', bindingRemoved: false });
    await expect(service.listPhpSites()).resolves.toEqual([]);
    await service.applyPhpSite(plan.planId);
    await expect(service.listPhpServers()).resolves.toEqual([]);
    await expect(service.suggestPhpServerPort()).resolves.toBe(8001);
    await expect(service.suggestPhpServerPort(plan.site.id)).resolves.toBe(8000);
    await expect(service.startPhpServer({ ...draft, host: '127.0.0.1', docroot: 'D:\\Projects\\other' }))
      .rejects.toMatchObject({ code: 'PHP_SERVER_PORT_IN_USE' });

    const refreshed = createMockRuntimeService(storage);
    await expect(refreshed.listPhpSites()).resolves.toEqual([plan.site]);
    await expect(refreshed.listPhpServers()).resolves.toEqual([]);
    const server = await refreshed.startSavedPhpSite(plan.site.id);
    expect(server).toMatchObject({ siteId: plan.site.id, runtimeId: draft.runtimeId, port: draft.port });
    await expect(refreshed.suggestPhpServerPort(plan.site.id)).resolves.toBe(8001);
    await expect(refreshed.openPhpSiteDirectory(plan.site.id)).resolves.toBeUndefined();
    await refreshed.stopPhpServer(server.serverId);
    await expect(refreshed.listPhpSites()).resolves.toEqual([plan.site]);
  });

  it('requires another port confirmation when a temporary website starts after planning', async () => {
    const service = createMockRuntimeService();
    const draft = { id: null, runtimeId: 'php-8.2-x64-nts', name: '网站', docroot: 'C:\\Projects\\demo', port: 8000, allowDuplicate: false };
    const plan = await service.planPhpSite(draft, null);
    const server = await service.startPhpServer({ ...draft, host: '127.0.0.1', port: 8001 });
    await expect(service.applyPhpSite(plan.planId)).rejects.toMatchObject({ code: 'PHP_SITE_ALREADY_RUNNING' });
    await expect(service.planPhpSite(draft, null)).rejects.toMatchObject({ code: 'PHP_SITE_ALREADY_RUNNING' });
    const approved = await service.planPhpSite({ ...draft, allowDuplicate: true }, null);
    await service.applyPhpSite(approved.planId);
    await expect(service.listPhpServers()).resolves.toEqual([server]);
  });

  it('requires duplicate consent, keeps the old instance on edit and stops only the confirmed removal', async () => {
    const service = createMockRuntimeService();
    const draft = {
      id: null, runtimeId: 'php-8.2-x64-nts', name: '本地网站', docroot: 'C:\\Projects\\demo', port: 8000, allowDuplicate: false,
    };
    const first = await service.planPhpSite(draft, null);
    await service.applyPhpSite(first.planId);
    const duplicate = { ...draft, docroot: 'c:/PROJECTS/DEMO/', port: 8001 };
    await expect(service.planPhpSite(duplicate, null)).rejects.toMatchObject({ code: 'PHP_SITE_ALREADY_SAVED' });
    const second = await service.planPhpSite({ ...duplicate, allowDuplicate: true }, null);
    await service.applyPhpSite(second.planId);
    const original = await service.startSavedPhpSite(first.site.id);
    const other = await service.startSavedPhpSite(second.site.id);

    const change = { ...draft, id: first.site.id, name: '编辑后名称', port: 8002 };
    const stale = await service.planPhpSite(change, first.site.id);
    expect(stale.serverId).toBe(original.serverId);
    await service.stopPhpServer(original.serverId);
    const restarted = await service.startSavedPhpSite(first.site.id);
    await expect(service.applyPhpSite(stale.planId)).rejects.toMatchObject({ code: 'PLAN_STALE' });
    await expect(service.listPhpServers()).resolves.toEqual([other, restarted]);

    const edit = await service.planPhpSite(change, first.site.id);
    await service.applyPhpSite(edit.planId);
    await expect(service.listPhpServers()).resolves.toEqual([other, restarted]);
    await expect(service.listPhpSites()).resolves.toEqual([edit.site, second.site]);
    const remove = await service.planPhpSite(null, second.site.id);
    expect(remove.serverId).toBe(other.serverId);
    service.cancelPhpSite(remove.planId);
    await expect(service.applyPhpSite(remove.planId)).rejects.toThrow('PLAN_REQUIRED');
    await service.applyPhpSite((await service.planPhpSite(null, second.site.id)).planId);
    await expect(service.listPhpServers()).resolves.toEqual([restarted]);
    await expect(service.listPhpSites()).resolves.toEqual([edit.site]);
    await service.stopPhpServer(restarted.serverId);
    await expect(service.startSavedPhpSite(first.site.id)).resolves.toMatchObject({ name: change.name, port: change.port });
  });

  it('keeps saved sites bound to their exact PHP through version changes, migration and only removing registration', async () => {
    const service = createMockRuntimeService();
    const runtimeId = 'php-8.3-x64-nts';
    const draft = { id: null, runtimeId, name: '网站', docroot: 'C:\\Projects\\demo', port: 8000, allowDuplicate: false };
    const { planId, site } = await service.planPhpSite(draft, null);
    await service.applyPhpSite(planId);
    const migrate = await service.planPhpFiles('migrate', runtimeId);
    await service.applyPhpFiles(migrate.planId);
    const [moved] = await service.listPhpSites();
    expect(moved).toMatchObject({ id: site.id, executablePath: 'R:\\MEnv\\env\\php\\8.3.14\\php.exe', bindingRemoved: false });
    const upgrade = await service.planPhpUpgrade(moved!.runtimeId, 'php-8.3.38-nts-x64', null);
    await service.applyPhpUpgrade(upgrade.planId);
    await expect(service.listPhpSites()).resolves.toEqual([moved]);
    const { planId: registration, runtime: manual } = await service.planPhpRegister('D:\\Tools\\php-8.5.11\\php.exe');
    await service.applyPhpRegister(registration);
    const manualSite = await service.planPhpSite({ ...draft, runtimeId: manual.id, port: 8001 }, null);
    await service.applyPhpSite(manualSite.planId);
    const live = await service.startSavedPhpSite(manualSite.site.id);
    await service.applyPhpFiles((await service.planPhpFiles('uninstall', manual.id, 'unregister')).planId);
    await service.scan();
    await expect(service.listPhpServers()).resolves.toEqual([live]);
    await expect(service.listPhpSites()).resolves.toContainEqual(expect.objectContaining({
      id: manualSite.site.id, executablePath: manual.path, bindingRemoved: true, problem: expect.any(String),
    }));
    await service.stopPhpServer(live.serverId);
    await expect(service.startSavedPhpSite(manualSite.site.id)).rejects.toMatchObject({ code: 'PHP_SITE_BINDING_UNAVAILABLE' });
  });

  it('protects stopped saved roots when another PHP is later registered inside one', async () => {
    const service = createMockRuntimeService();
    await service.applyPhpSite((await service.planPhpSite({
      id: null, runtimeId: 'php-8.2-x64-nts', name: '本地网站', docroot: 'C:\\Projects\\demo', port: 8000, allowDuplicate: false,
    }, null)).planId);
    const { planId, runtime } = await service.planPhpRegister('C:\\Projects\\demo\\php-8.5.11\\php.exe');
    await service.applyPhpRegister(planId);
    await expect(service.planPhpFiles('uninstall', runtime.id, 'delete-directory')).rejects.toThrow(/已保存网站.*本地网站/);
    await expect(service.planPhpFiles('uninstall', runtime.id, 'unregister')).resolves.toMatchObject({ planId: expect.any(String) });
  });

  it('rejects website roots that overlap PHP installations, the client or the data directory', async () => {
    const service = createMockRuntimeService();
    const request = { runtimeId: 'php-8.3-x64-nts', host: '127.0.0.1', port: 8000 };
    for (const docroot of [
      'D:/DEVTOOLS',
      'D:/DevTools/php-7.4.33/public',
      'R:/MEnv/docs',
      'C:/Users/Developer/AppData/Local',
    ]) {
      await expect(service.startPhpServer({ ...request, docroot })).rejects.toMatchObject({ code: 'PLATFORM_ERROR' });
    }
    const docroot = 'D:\\DevTools\\php-7.4.33-sites';
    await expect(service.startPhpServer({ ...request, docroot })).resolves.toMatchObject({ docroot });
  });

  it('matches native website name and loopback validation', async () => {
    const service = createMockRuntimeService();
    const request = { runtimeId: 'php-8.3-x64-nts', docroot: 'C:\\web', host: '127.0.0.1', port: 8000 };
    for (const input of [
      { name: ' ' },
      { name: '站点\n' },
      { name: '字'.repeat(81) },
      { host: '0.0.0.0' },
      { port: 1023 },
      { docroot: 'C:\\' },
    ]) {
      await expect(service.startPhpServer({ ...request, ...input })).rejects.toMatchObject({ code: 'PLATFORM_ERROR' });
    }
    await expect(service.startPhpServer({ ...request, docroot: `C:\\${'字'.repeat(81)}\\public` }))
      .resolves.toMatchObject({ name: '字'.repeat(80) });
    await expect(service.startPhpServer({ ...request, port: 8001 })).resolves.toMatchObject({ name: 'web' });
  });

  it('keeps a site using another PHP version when a new uninstall directory overlaps its root', async () => {
    const service = createMockRuntimeService();
    const site = await service.startPhpServer({
      runtimeId: 'php-8.3-x64-nts', host: '127.0.0.1', port: 8000, docroot: 'D:\\Shared\\public', name: '共享站点',
    });
    const registration = await service.planPhpRegister('D:\\Shared\\php.exe');
    await service.applyPhpRegister(registration.planId);
    await expect(service.planPhpFiles('uninstall', registration.runtime.id, 'delete-directory')).rejects.toMatchObject({
      code: 'PLATFORM_ERROR', message: expect.stringContaining('共享站点'),
    });
    const plan = await service.planPhpFiles('uninstall', registration.runtime.id, 'unregister');
    await service.applyPhpFiles(plan.planId);
    await expect(service.listPhpServers()).resolves.toEqual([site]);
  });

  it('simulates found, missing, and unreadable external configurations independently', async () => {
    const service = createMockRuntimeService();
    const diagnostics = await service.diagnoseWebServers();
    expect(diagnostics).toMatchObject([
      { server: 'IIS', detected: true, checkedPaths: [expect.any(String)], phpReferences: [expect.any(String)], readErrors: [] },
      { server: 'Apache', detected: false, checkedPaths: [expect.any(String)], configPaths: [], readErrors: [] },
      { server: 'Nginx', checkedPaths: [expect.any(String)], configPaths: [], readErrors: [expect.stringContaining('模拟')] },
    ]);
  });

  it('updates the saved preview only after apply and detects a competing draft', async () => {
    const service = createMockRuntimeService();
    const runtimeId = 'php-8.3-x64-nts';
    const source = await service.readPhpIni(runtimeId);
    const stale = await service.planPhpIniSave(source, 'extension=mbstring');
    const approved = await service.planPhpIniSave(source, 'zend_extension=opcache');
    await expect(service.readPhpIni(runtimeId)).resolves.toEqual(source);

    await expect(service.applyPhpIniSave(approved.planId)).resolves.toMatchObject({ path: source.targetPath });
    await expect(service.applyPhpIniSave(stale.planId)).rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.readPhpIni(runtimeId)).resolves.toMatchObject({ path: source.targetPath, content: 'zend_extension=opcache' });
  });

  it('creates a project ini from the version original and backs up confirmed edits', async () => {
    const service = createMockRuntimeService();
    const runtimeId = 'php-7.4-x64-ts';
    const project = { projectRoot: 'D:\\Sites\\demo', runDirectory: 'public' };
    const version = await service.readPhpIni(runtimeId);
    const source = await service.readPhpIni(runtimeId, project);
    const targetPath = project.projectRoot + '\\.cxszn_menv\\php.ini';
    const inspection = { ...project, runtimeId, port: null, excludeSiteId: null, serverMode: 'php', iniMode: 'custom', iniPath: targetPath } as const;
    expect(source).toMatchObject({ project, path: null, targetPath, extensionDir: version.extensionDir,
      template: { path: version.path, content: version.content, sha256: version.sourceSha256 } });
    expect(source.legacy).toBeUndefined();
    await expect(service.readPhpIni(runtimeId, { ...project, runDirectory: '.' })).rejects.toThrow(/运行目录/);
    await expect(service.inspectPhpSiteProject(inspection)).resolves.toMatchObject({
      iniProblem: expect.stringMatching(/php.ini/), canCreateProjectIni: true,
    });
    expect((await service.inspectPhpSiteProject({ ...inspection, runDirectory: '.' })).canCreateProjectIni).toBeUndefined();
    await expect(service.planPhpIniSave({ ...source, targetPath: project.projectRoot + '\\custom.ini' }, version.content))
      .rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.planPhpIniSave({ ...source, template: { ...source.template!, content: 'unapproved' } }, 'unapproved'))
      .rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.planPhpIniSave(source, 'memory_limit=512M')).rejects.toThrow();
    const creating = await service.planPhpIniSave(source, version.content);
    const competing = await service.planPhpIniSave(source, version.content);
    expect(await service.readPhpIni(runtimeId, project)).toEqual(source);
    await expect(service.applyPhpIniSave(creating.planId)).resolves.toMatchObject({ path: targetPath, backupPath: null });
    await expect(service.applyPhpIniSave(competing.planId)).rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.inspectPhpSiteProject(inspection)).resolves.toMatchObject({ iniProblem: null });
    await expect(service.inspectPhpSiteProject({ ...inspection, runDirectory: '.' })).rejects.toThrow(/运行目录包含/);
    const created = await service.readPhpIni(runtimeId, project);
    expect(created).toMatchObject({ path: targetPath, content: version.content });
    const edited = await service.planPhpIniSave(created, 'memory_limit=512M');
    await expect(service.applyPhpIniSave(edited.planId)).resolves.toMatchObject({ path: targetPath, backupPath: expect.stringMatching(/backups/) });
    expect(await service.readPhpIni(runtimeId)).toEqual(version);
    await expect(service.readPhpIni(runtimeId, project)).resolves.toMatchObject({ content: 'memory_limit=512M' });
  });

  it('withholds project ini creation while a saved site exposes the proposed path', async () => {
    const service = createMockRuntimeService();
    const runtimeId = 'php-7.4-x64-ts';
    const projectRoot = 'D:\\Sites\\demo';
    const { planId, site } = await service.planPhpSite({
      id: null, runtimeId, name: '旧站点', docroot: projectRoot, port: 8000, allowDuplicate: false,
    }, null);
    await service.applyPhpSite(planId);
    const project = { projectRoot, runDirectory: 'public' };
    const report = await service.inspectPhpSiteProject({
      ...project, runtimeId, port: 8000, excludeSiteId: site.id, serverMode: 'php', iniMode: 'custom',
      iniPath: projectRoot + '\\.cxszn_menv\\php.ini',
    });
    expect(report.iniProblem).toMatch(/php.ini/);
    expect(report.canCreateProjectIni).toBeUndefined();
    await expect(service.readPhpIni(runtimeId, project)).rejects.toThrow(/运行目录之外/);
  });

  it('requires a version ini for a new project copy and detects a changed template at plan and apply', async () => {
    const service = createMockRuntimeService();
    const project = { projectRoot: 'D:\\Sites\\demo', runDirectory: 'public' };
    const runtimeId = 'php-8.3-x64-nts';
    const missing = await service.readPhpIni(runtimeId, project);
    expect(missing).toMatchObject({ path: null, template: null });
    await expect(service.planPhpIniSave(missing, '')).rejects.toThrow(/先创建/);
    const version = await service.readPhpIni(runtimeId);
    expect(version).toMatchObject({ path: null, template: { path: expect.stringMatching(/php.ini-development$/), content: expect.any(String) } });
    await service.applyPhpIniSave((await service.planPhpIniSave(version, version.template!.content)).planId);
    const ready = await service.readPhpIni(runtimeId, project);
    const planned = await service.planPhpIniSave(ready, ready.template!.content);
    await service.applyPhpIniSave((await service.planPhpIniSave(await service.readPhpIni(runtimeId), 'memory_limit=512M')).planId);
    await expect(service.planPhpIniSave(ready, ready.template!.content)).rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.applyPhpIniSave(planned.planId)).rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.readPhpIni(runtimeId, project)).resolves.toMatchObject({ path: null, template: { content: 'memory_limit=512M' } });
  });

  it.each(['local', 'legacy'])('requires an explicit choice and preserves the existing file when choosing %s', async (choice) => {
    const service = createMockRuntimeService();
    const source = await service.readPhpIni('php-8.2-x64-nts');
    expect(source.path).toBe('R:\\MEnv\\env\\php\\8.2.26\\php.ini');
    const { path, sha256, content: legacyContent } = source.legacy!;
    expect(path).toContain('php-ini\\R\\MEnv\\env\\php\\8.2.26\\php.exe\\php.ini');
    expect(legacyContent).not.toBe(source.content);
    await expect(service.planPhpFiles('uninstall', source.runtimeId)).rejects.toThrow(/旧版 php.ini/);
    await expect(service.planPhpUpgrade(source.runtimeId, 'php-8.2.37-nts-x64', null)).rejects.toThrow(/配置冲突/);
    const options = { externalConfirmed: false, legacy: { path, sha256 } };
    const content = choice === 'local' ? source.content : legacyContent;
    await expect(service.planPhpIniSave(source, content)).rejects.toThrow();
    await expect(service.planPhpIniSave(source, 'memory_limit=512M', options)).rejects.toThrow();
    const plan = await service.planPhpIniSave(source, content, options);
    const competing = await service.planPhpIniSave(source, content, options);
    await expect(service.readPhpIni(source.runtimeId)).resolves.toEqual(source);
    const saved = await service.applyPhpIniSave(plan.planId);
    expect(saved.path).toBe(source.path);
    if (choice === 'local') expect(saved.backupPath).toBeNull();
    else expect(saved.backupPath).toMatch(/backups/);
    await expect(service.readPhpIni(source.runtimeId)).resolves.toMatchObject({ content, legacy: null });
    await expect(service.applyPhpIniSave(competing.planId)).rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.planPhpUpgrade(source.runtimeId, 'php-8.2.37-nts-x64', null)).resolves.toMatchObject({
      phpUpgrade: { configSource: source.path },
    });
  });

  it('backs up the selected external file before overwriting it and rejects stale backup plans', async () => {
    const service = createMockRuntimeService();
    const source = await service.readPhpIni('php-7.4-x64-ts');
    expect(source).toMatchObject({ path: 'D:\\DevTools\\php-7.4.33\\php.ini', targetPath: source.path, legacy: null });
    const inspection = await service.inspectPhpSiteProject({
      projectRoot: 'D:\\Site', runDirectory: '.', runtimeId: source.runtimeId, port: 8000,
      excludeSiteId: null, serverMode: 'php', iniMode: 'version', iniPath: null,
    });
    expect(inspection).toMatchObject({ versionIniPath: source.path, versionIniExists: true, iniProblem: null });
    const backup = await service.planPhpIniBackup(source.runtimeId);
    const plan = await service.planPhpIniSave(source, 'memory_limit=512M', { externalConfirmed: true, legacy: null });
    const result = await service.applyPhpIniSave(plan.planId);
    expect(result).toMatchObject({ path: source.path, backupPath: expect.stringMatching(/backups/) });
    await expect(service.applyPhpIniBackup(backup.planId)).rejects.toThrow('PHP_INI_SOURCE_CHANGED');
    await expect(service.openPhpIniDirectory(source.runtimeId)).rejects.toThrow(/浏览器预览/);
  });

  it('cancels a pending install idempotently without changing the environment', async () => {
    const service = createMockRuntimeService();
    const before = await service.getSnapshot();
    const plan = await service.planPhpInstall('php-8.4.26-nts-x64');
    expect(await service.listPhpInstallPlans()).toEqual([plan]);

    await expect(service.cancelPhpInstall(plan.planId)).resolves.toBeUndefined();
    await expect(service.cancelPhpInstall(plan.planId)).resolves.toBeUndefined();
    await expect(service.listPhpInstallPlans()).resolves.toEqual([]);
    await expect(service.applyPhpInstall(plan.planId)).rejects.toThrow('PLAN_CANCELLED');
    await expect(service.getSnapshot()).resolves.toEqual(before);
    expect((await service.listPhpCatalog()).find((artifact) => artifact.version === '8.4.26')?.installed).toBe(false);

    const replacement = await service.planPhpInstall('php-8.4.26-nts-x64');
    expect(replacement.planId).not.toBe(plan.planId);
    const installed = await service.applyPhpInstall(replacement.planId);
    const runtime = installed.runtimes.find(({ version }) => version === '8.4.26');
    expect(runtime?.activation).toBe('disabled');
    await expect(service.readPhpIni(runtime!.id)).resolves.toMatchObject({
      path: 'R:\\MEnv\\env\\php\\8.4.26\\php.ini', sourceSha256: expect.stringMatching(/^[0-9a-f]{64}$/),
    });
  });

  it('rejects cancellation of completed or missing install plans', async () => {
    const service = createMockRuntimeService();
    const plan = await service.planPhpInstall('php-8.4.26-nts-x64');
    await service.applyPhpInstall(plan.planId);

    await expect(service.cancelPhpInstall(plan.planId)).rejects.toThrow('OPERATION_NOT_CANCELLABLE');
    await expect(service.cancelPhpInstall('missing-plan')).rejects.toThrow('PLAN_REQUIRED');
  });
});
