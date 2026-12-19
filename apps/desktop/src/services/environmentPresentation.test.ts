import { expect, it } from 'vitest';
import { formatRecordedTime, filterEnvironmentRuntimes } from './environmentPresentation';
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
