import { describe, expect, it } from 'vitest';
import { groupPhpCatalog, groupPhpRuntimes, latestPhpUpgrade } from './phpVersions';
import type { RuntimeCatalogArtifact, RuntimeRecord } from '../types/runtime';

const runtime = (version: string, overrides: Partial<RuntimeRecord> = {}): RuntimeRecord => ({
  id: version, family: 'php', name: 'PHP', version, architecture: 'x64', ts: 'nts',
  availability: 'managed', source: 'managed', activation: 'disabled', health: 'healthy', operation: 'idle',
  path: `C:\\MEnv\\env\\php\\${version}\\php.exe`, detail: '', lastCheckedAt: '', ...overrides,
});

const artifact = (version: string, overrides: Partial<RuntimeCatalogArtifact> = {}): RuntimeCatalogArtifact => ({
  artifactId: version, family: 'php', version, architecture: 'x64', threadSafety: 'nts',
  lifecycle: 'supported', legacy: false, archival: false, installed: false, available: true, ...overrides,
});

describe('PHP patch groups', () => {
  it('prioritizes active, then the most recent upgrade or rollback, then numeric version', () => {
    const original = runtime('8.3.9');
    const previous = runtime('8.3.8');
    const newer = runtime('8.3.10');
    const newest = runtime('8.3.11');
    const history = [
      { action: 'upgrade' as const, runtimeId: newer.id, previousRuntimeId: original.id },
      { action: 'rollback' as const, runtimeId: original.id, previousRuntimeId: newer.id },
    ];
    const records = [original, previous, newer, newest];
    expect(groupPhpRuntimes(records)[0]?.current.id).toBe(newest.id);
    expect(groupPhpRuntimes(records, history.slice(0, 1))[0]?.rollback?.id).toBe(original.id);
    const rolledBack = groupPhpRuntimes(records, history)[0];
    expect(rolledBack?.current.id).toBe(original.id);
    expect(rolledBack?.rollback).toBeUndefined();
    expect(rolledBack?.history.map(({ id }) => id)).toEqual([newest.id, newer.id, previous.id]);
    const active = groupPhpRuntimes([{ ...previous, activation: 'active' }, ...records.filter((r) => r !== previous)], history)[0];
    expect(active?.current.id).toBe(previous.id);
  });

  it('keeps other branches, architectures, builds and external paths independent', () => {
    const independent = [
      runtime('8.3.10', { id: 'ts', ts: 'ts' }),
      runtime('8.3.10', { id: 'x86', architecture: 'x86' }),
      runtime('8.4.10'),
      runtime('8.3.10', { id: 'manual', source: 'manual', availability: 'manual' }),
      runtime('8.3.10', { id: 'detected', source: 'detected-unmanaged', availability: 'detected-unmanaged' }),
    ];
    const rows = groupPhpRuntimes([runtime('8.3.9'), ...independent, runtime('8.3.10')]);
    expect(rows.map(({ current }) => current.id)).toEqual(['8.3.10', ...independent.map(({ id }) => id)]);
    expect(rows[0]?.history.map(({ id }) => id)).toEqual(['8.3.9']);
  });

  it('follows migrations and does not treat an uninstalled and reinstalled patch as the original', () => {
    const current = runtime('8.3.9');
    const previous = runtime('8.3.8');
    const migrated = { ...current, id: 'migrated-current' };
    const migratedPrevious = { ...previous, id: 'migrated-previous' };
    const records = [migrated, migratedPrevious, runtime('8.3.10')];
    const history = [
      { action: 'upgrade' as const, runtimeId: current.id, previousRuntimeId: previous.id },
      { action: 'migrate' as const, runtimeId: migrated.id, previousRuntimeId: current.id },
      { action: 'migrate' as const, runtimeId: migratedPrevious.id, previousRuntimeId: previous.id },
    ];
    const group = groupPhpRuntimes(records, history)[0];
    expect(group?.current.id).toBe(migrated.id);
    expect(group?.rollback?.id).toBe(migratedPrevious.id);
    const reinstalled = [
      ...history,
      { action: 'uninstall' as const, runtimeId: migratedPrevious.id },
      { action: 'install' as const, runtimeId: migratedPrevious.id },
    ];
    expect(groupPhpRuntimes(records, reinstalled)[0]?.rollback).toBeUndefined();
    expect(groupPhpRuntimes(records, [...reinstalled, { action: 'uninstall', runtimeId: migrated.id },
      { action: 'install', runtimeId: migrated.id }])[0]?.current.id).toBe('8.3.10');
  });

  it('offers only a newer signed matching target and keeps an already installed target switchable', () => {
    const current = runtime('8.3.9');
    const signed = artifact('8.3.10', { installed: true });
    const official = artifact('8.3.11', { officialOnly: true, available: false });
    const ts = artifact('8.3.12', { threadSafety: 'ts' });
    const nextBranch = artifact('8.4.1');
    const revoked = artifact('8.3.13', { lifecycle: 'revoked' });
    const eol = artifact('8.3.12', { lifecycle: 'eol', legacy: true, archival: true });
    const history = artifact('8.3.8');
    const all = [official, history, revoked, signed, ts, nextBranch, eol];
    expect(latestPhpUpgrade(current, all)).toBe(signed);
    expect(latestPhpUpgrade({ ...current, source: 'manual', availability: 'manual' }, all)).toBeUndefined();
    const catalog = groupPhpCatalog(all).find(({ featured }) => featured === signed);
    expect(catalog?.official).toEqual([official]);
    expect(catalog?.history).toEqual([revoked, eol, history]);
  });
});
