import { familyLabels, type RuntimeFamily, type RuntimeRecord } from '../types/runtime';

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
