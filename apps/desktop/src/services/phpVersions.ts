import { managedPhpPath, type PhpHistoryEntry, type RuntimeCatalogArtifact, type RuntimeRecord } from '../types/runtime';

type PhpBuild = Pick<RuntimeRecord, 'version' | 'architecture'>;

export function phpBuildKey({ version, architecture }: PhpBuild, threadSafety?: string): string | undefined {
  const branch = /^(\d+\.\d+)\.\d+$/.exec(version)?.[1];
  if (branch && architecture !== 'unknown' && (threadSafety === 'ts' || threadSafety === 'nts')) {
    return `${branch}-${architecture}-${threadSafety}`;
  }
}

export const comparePhpVersions = (a: string, b: string) => a.localeCompare(b, 'en', { numeric: true });

export const supportsBundledComposer = (version: string) => /^\d+\.\d+\.\d+$/.test(version) && comparePhpVersions(version, '7.2.5') >= 0;

export interface RuntimeGroup {
  key: string;
  current: RuntimeRecord;
  history: RuntimeRecord[];
  rollback?: RuntimeRecord | undefined;
}

export function previousPhpUpgradeRuntime(history: readonly PhpHistoryEntry[], runtimeId: string): string | undefined {
  for (let index = history.length - 1; index >= 0; index--) {
    const { action, runtimeId: changedId, previousRuntimeId } = history[index]!;
    if (changedId !== runtimeId) continue;
    if (action === 'install' || action === 'uninstall') return;
    if (action === 'migrate' && previousRuntimeId) runtimeId = previousRuntimeId;
    if (action !== 'upgrade' || !previousRuntimeId) continue;
    let target = previousRuntimeId;
    for (const change of history.slice(index + 1)) {
      if ((change.action === 'uninstall' || change.action === 'install') && change.runtimeId === target) return;
      if (change.action === 'migrate' && change.previousRuntimeId === target) target = change.runtimeId;
    }
    return target;
  }
}

export function groupPhpRuntimes(runtimes: RuntimeRecord[], history: readonly PhpHistoryEntry[] = []): RuntimeGroup[] {
  const builds = new Map<string, RuntimeRecord[]>();
  for (const runtime of runtimes) {
    const key = (managedPhpPath(runtime) && phpBuildKey(runtime, runtime.ts)) || runtime.id;
    const group = builds.get(key);
    if (group) group.push(runtime);
    else builds.set(key, [runtime]);
  }
  const lastChange = new Map<string, number>();
  history.forEach(({ action, runtimeId, previousRuntimeId }, index) => {
    if (action === 'upgrade' || action === 'rollback') lastChange.set(runtimeId, index);
    if (action === 'install' || action === 'uninstall') lastChange.delete(runtimeId);
    if (action === 'migrate' && previousRuntimeId) {
      const oldChange = lastChange.get(previousRuntimeId);
      lastChange.delete(previousRuntimeId);
      if (oldChange !== undefined) lastChange.set(runtimeId, oldChange);
    }
  });
  return [...builds].map(([key, records]) => {
    records.sort((a, b) => comparePhpVersions(b.version, a.version));
    const recent = records.reduce((latest, candidate) => (lastChange.get(candidate.id) ?? -1) > (lastChange.get(latest.id) ?? -1) ? candidate : latest, records[0]!);
    const current = records.find(({ activation }) => activation === 'active') ?? recent;
    const rollbackId = history[lastChange.get(current.id) ?? -1]?.action === 'upgrade'
      ? previousPhpUpgradeRuntime(history, current.id) : undefined;
    const rollback = records.find(({ id, version, activation }) => id === rollbackId && activation === 'disabled'
      && comparePhpVersions(version, current.version) < 0);
    return { key, current, history: records.filter((record) => record !== current), rollback };
  });
}

export function isInstallable(artifact: RuntimeCatalogArtifact): boolean {
  return artifact.family === 'php' && !artifact.officialOnly && artifact.available && artifact.lifecycle !== 'revoked';
}

function isSignedStable(artifact: RuntimeCatalogArtifact): boolean {
  return isInstallable(artifact) && artifact.lifecycle === 'supported' && !artifact.legacy && !artifact.archival;
}

export function matchesPhpArtifact(runtime: RuntimeRecord, artifact: RuntimeCatalogArtifact): boolean {
  return runtime.family === 'php' && runtime.version === artifact.version && runtime.architecture === artifact.architecture
    && runtime.ts === artifact.threadSafety && Boolean(runtime.path);
}

export function canUpgradeTo(runtime: RuntimeRecord, artifact: RuntimeCatalogArtifact): boolean {
  const build = phpBuildKey(runtime, runtime.ts);
  return Boolean(managedPhpPath(runtime) && build && build === phpBuildKey(artifact, artifact.threadSafety))
    && (runtime.activation === 'active' || runtime.activation === 'disabled')
    && isSignedStable(artifact) && comparePhpVersions(artifact.version, runtime.version) > 0;
}

export function latestPhpUpgrade(runtime: RuntimeRecord, artifacts: RuntimeCatalogArtifact[]): RuntimeCatalogArtifact | undefined {
  return artifacts.filter((artifact) => canUpgradeTo(runtime, artifact))
    .sort((a, b) => comparePhpVersions(b.version, a.version))[0];
}

export function groupPhpCatalog(artifacts: RuntimeCatalogArtifact[]) {
  const builds = new Map<string, RuntimeCatalogArtifact[]>();
  for (const artifact of artifacts.slice().sort((a, b) => comparePhpVersions(b.version, a.version))) {
    const key = phpBuildKey(artifact, artifact.threadSafety) ?? artifact.artifactId;
    const group = builds.get(key);
    if (group) group.push(artifact);
    else builds.set(key, [artifact]);
  }
  return [...builds].map(([key, entries]) => {
    const signed = entries.filter((artifact) => !artifact.officialOnly);
    const featured = signed.find(isSignedStable) ?? signed.find(isInstallable) ?? signed[0] ?? entries[0]!;
    return {
      key, featured,
      history: signed.filter((artifact) => artifact !== featured),
      official: entries.filter((artifact) => artifact.officialOnly && artifact !== featured),
      archival: featured.legacy || featured.archival || featured.lifecycle === 'eol' || featured.lifecycle === 'archival',
    };
  });
}
