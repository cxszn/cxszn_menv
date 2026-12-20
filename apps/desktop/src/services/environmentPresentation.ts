import { familyLabels, type EnvironmentSnapshot, type RuntimeFamily, type RuntimeRecord } from '../types/runtime';

export function environmentCommandBindings(snapshot: EnvironmentSnapshot | null): Record<string, string> {
  const lease = snapshot?.pathLease;
  if (!lease?.enabled) return {};
  const bindings = lease.phpCommands && Object.keys(lease.phpCommands).length
    ? lease.phpCommands : lease.runtimeId ? { php: lease.runtimeId } : {};
  return Object.fromEntries(Object.entries(bindings).filter(([command, id]) => /^(?:php|composer)(?:\d\d)?$/.test(command)
    && snapshot!.runtimes.some((runtime) => runtime.id === id && runtime.family === 'php' && runtime.activation === 'active')));
}

export function composerCommandEffects(
  before: Record<string, string>, after: Record<string, string> | undefined, labels: Record<string, string>, fallbackLabel?: string,
): string[] {
  if (!after) return [];
  const changed = new Map<string | null, string[]>();
  for (const command of new Set([...Object.keys(before), ...Object.keys(after)])) {
    if (!/^composer(?:\d\d)?$/.test(command) || before[command] === after[command]) continue;
    const target = after[command] ?? null;
    changed.set(target, [...(changed.get(target) ?? []), command]);
  }
  return [...changed].map(([target, commands]) => target
    ? `${commands.join('、')} 将指向 ${labels[target] ?? fallbackLabel ?? target}。`
    : `将移除 MEnv 的 ${commands.join('、')} 映射。`);
}

export function formatRecordedTime(value: string | null | undefined, empty = '尚未检查') {
  if (!value) return empty;
  const numeric = /^\d+(?:\.\d+)?Z?$/.test(value) ? Number(value.replace(/Z$/, '')) : null;
  const date = new Date(numeric === null ? value : numeric < 100_000_000_000 ? numeric * 1000 : numeric);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString('zh-CN', { hour12: false });
}

export function filterEnvironmentRuntimes(runtimes: RuntimeRecord[], family: RuntimeFamily | 'all', search: string) {
  const query = search.trim().toLocaleLowerCase();
  return runtimes.filter((runtime) => (family === 'all' || runtime.family === family)
    && (!query || [familyLabels[runtime.family], runtime.name, runtime.version, runtime.path ?? '']
      .some((value) => value.toLocaleLowerCase().includes(query))));
}
