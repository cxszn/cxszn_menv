import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { invoke } from '@tauri-apps/api/core';
import { createClientUpdateService } from './clientUpdate';

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), Channel: class {} }));
const ipc = vi.mocked(invoke);
beforeEach(() => {
  ipc.mockReset();
  vi.stubGlobal('window', { __TAURI_INTERNALS__: {} });
});
afterEach(() => vi.unstubAllGlobals());

it('checks without approval, reuses download authorization on a lost reply and confirms launch separately', async () => {
  const service = createClientUpdateService();
  const progress = vi.fn();
  ipc.mockResolvedValueOnce({ ok: true, result: { status: 'available', planId: 'plan' } })
    .mockResolvedValueOnce({ ok: true, result: 'download-token' })
    .mockRejectedValueOnce(new Error('lost'))
    .mockResolvedValueOnce({ ok: true, result: { path: 'file', operationId: 'id' } })
    .mockResolvedValueOnce({ ok: true, result: null })
    .mockResolvedValueOnce({ ok: true, result: 'install-token' })
    .mockResolvedValueOnce({ ok: true, result: null });
  await service.check();
  expect(ipc.mock.calls).toEqual([['check_client_update', undefined]]);
  await expect(service.download('plan', progress)).rejects.toThrow();
  await service.download('plan', progress);
  await service.open('plan', 'folder');
  await service.open('plan', 'install');
  expect(ipc.mock.calls.map(([name]) => name)).toEqual([
    'check_client_update', 'confirm_client_update', 'download_client_update', 'download_client_update',
    'open_client_update_folder', 'confirm_client_update', 'install_client_update',
  ]);
  const first = ipc.mock.calls[2]![1];
  expect(first).toMatchObject({ planId: 'plan', token: 'download-token', idempotencyKey: expect.any(String) });
  expect(ipc.mock.calls[3]![1]).toMatchObject({ idempotencyKey: (first as Record<string, string>).idempotencyKey });
  expect(ipc.mock.calls[6]![1]).toMatchObject({ token: 'install-token', planId: 'plan' });
});

it('cancels pending authorization before applying a download', async () => {
  const service = createClientUpdateService();
  ipc.mockResolvedValueOnce({ ok: true, result: 'old' }).mockResolvedValueOnce({ ok: true, result: null });
  const pending = service.download('plan', vi.fn());
  await service.cancel('plan');
  await expect(pending).rejects.toThrow();
  expect(ipc.mock.calls.map(([name]) => name)).toEqual(['confirm_client_update', 'cancel_client_update']);
});
