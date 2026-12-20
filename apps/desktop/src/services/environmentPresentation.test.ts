import { expect, it } from 'vitest';
import { composerCommandEffects, environmentCommandBindings, formatRecordedTime, filterEnvironmentRuntimes } from './environmentPresentation';
import { createMockRuntimeService } from './mockRuntimeService';

it('formats the recorded scan time rather than the current time', () => {
  const value = new Date('2026-12-19T01:02:03Z');
  const expected = value.toLocaleString('zh-CN', { hour12: false });
  expect(formatRecordedTime('2026-12-19T01:02:03Z')).toBe(expected);
  expect(formatRecordedTime(`${value.getTime() / 1000}Z`)).toBe(expected);
  expect(formatRecordedTime(String(value.getTime()))).toBe(expected);
  expect(formatRecordedTime('2026/12/19 09:02:03')).toBe(new Date('2026/12/19 09:02:03').toLocaleString('zh-CN', { hour12: false }));
  expect(formatRecordedTime(null, '尚未扫描')).toBe('尚未扫描');
  expect(formatRecordedTime('历史时间未识别')).toBe('历史时间未识别');
});

it('combines an actual runtime family with case-insensitive name, version and path search', async () => {
  const { runtimes } = await createMockRuntimeService().getSnapshot();
  const python = runtimes.find(({ family }) => family === 'python')!;
  expect(filterEnvironmentRuntimes(runtimes, 'python', python.version)).toEqual([python]);
  expect(filterEnvironmentRuntimes(runtimes, 'php', python.version)).toEqual([]);
  const php = runtimes.find(({ family, path }) => family === 'php' && path)!;
  expect(filterEnvironmentRuntimes(runtimes, 'all', php.path!.toUpperCase())).toContainEqual(php);
});

it('presents only recorded active commands and never invents Composer for old snapshots', async () => {
  const snapshot = await createMockRuntimeService().getSnapshot();
  const runtime = snapshot.runtimes[0]!;
  snapshot.pathLease.phpCommands = { php: runtime.id, php83: runtime.id, composer: runtime.id, composer83: runtime.id, composer82: 'missing' };
  expect(environmentCommandBindings(snapshot)).toEqual({ php: runtime.id, php83: runtime.id, composer: runtime.id, composer83: runtime.id });
  delete snapshot.pathLease.phpCommands;
  expect(environmentCommandBindings(snapshot)).toEqual({ php: runtime.id });
  snapshot.pathLease.phpCommands = {};
  expect(environmentCommandBindings(snapshot)).toEqual({ php: runtime.id });
  snapshot.pathLease.phpCommands = { php: runtime.id };
  expect(environmentCommandBindings(snapshot)).toEqual({ php: runtime.id });
  snapshot.pathLease.phpCommands = { php83: runtime.id };
  expect(environmentCommandBindings(snapshot)).toEqual({ php83: runtime.id });
  snapshot.pathLease.enabled = false;
  expect(environmentCommandBindings(snapshot)).toEqual({});
});

it('describes exact Composer additions, retargeting and removals from the approved bindings', () => {
  const before = { composer: 'old', composer83: 'old', composer85: 'other' };
  expect(composerCommandEffects(before, { composer: 'new', composer83: 'new', composer85: 'other' }, { new: 'PHP 8.3.38' }))
    .toEqual(['composer、composer83 将指向 PHP 8.3.38。']);
  expect(composerCommandEffects(before, { composer85: 'other' }, {})).toEqual(['将移除 MEnv 的 composer、composer83 映射。']);
  expect(composerCommandEffects({}, undefined, {})).toEqual([]);
});
