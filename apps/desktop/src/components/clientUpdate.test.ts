import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { expect, it, vi } from 'vitest';
import type { ClientUpdateInfo, ClientUpdateService } from '../services/clientUpdate';
import ClientUpdateDialog from './ClientUpdateDialog.vue';
import { useClientUpdate } from './clientUpdate';

const installer: ClientUpdateInfo = {
  currentVersion: '0.0.3', version: '0.0.4', prerelease: true, notes: '修复启动问题',
  status: 'available', packageKind: 'installer', planId: 'update', fileName: 'update.exe', sizeBytes: 200,
};

function setup(info = installer) {
  const readSites = vi.fn<() => Promise<'clear' | 'running' | 'unknown'>>().mockResolvedValue('clear');
  const service = {
    check: vi.fn().mockResolvedValue(info),
    download: vi.fn<ClientUpdateService['download']>().mockResolvedValue({ path: 'update.exe', operationId: 'download' }),
    cancel: vi.fn().mockResolvedValue(undefined),
    open: vi.fn().mockResolvedValue(undefined),
  } satisfies ClientUpdateService;
  return { service, readSites, update: useClientUpdate(service, readSites) };
}

it('identifies GitHub, Windows signing status and the saved package location', async () => {
  const { update } = setup();
  await update.show();
  await update.download();
  const html = await renderToString(createSSRApp(ClientUpdateDialog, { update, preview: false }));
  expect(html).toContain('GitHub');
  expect(html).toContain('未进行 Windows 代码签名');
  expect(html).toContain('下载位置');
});

it('checks only on request and requires a verified plan to start a download', async () => {
  const { service, update } = setup({ ...installer, status: 'unavailable' });
  expect(service.check).not.toHaveBeenCalled();
  await update.show();
  await update.download();
  expect(service.check).toHaveBeenCalledOnce();
  expect(service.download).not.toHaveBeenCalled();
});

it('keeps an active download when hidden and makes cancellation explicit', async () => {
  const { service, update } = setup();
  let rejectTransfer!: (reason: Error) => void;
  const transfer = new Promise<Awaited<ReturnType<ClientUpdateService['download']>>>((_resolve, reject) => { rejectTransfer = reject; });
  service.download.mockImplementationOnce((_plan, progress) => {
    progress(50);
    return transfer;
  });
  service.cancel.mockImplementationOnce(async () => { rejectTransfer(new Error('已取消')); });
  await update.show();
  const download = update.download();
  update.hide();
  expect(update.state.visible).toBe(false);
  expect(update.entryLabel.value).toBe('MEnv 更新下载中 25%');
  expect(service.cancel).not.toHaveBeenCalled();
  await update.show();
  expect(service.check).toHaveBeenCalledOnce();
  await update.cancel();
  await download;
  expect(service.cancel).toHaveBeenCalledWith('update');
  expect(update.state.cancelled).toBe(true);
  expect(update.state.file).toBeNull();
});

it('offers another confirmed attempt after download failure', async () => {
  const { service, update } = setup();
  service.download.mockRejectedValueOnce(new Error('更新包核验失败'));
  await update.show();
  await update.download();
  expect(update.state.error).toBe('更新包核验失败');
  expect(update.state.file).toBeNull();
  await update.openPackage('folder');
  expect(service.open).not.toHaveBeenCalled();
  await update.download();
  expect(update.state.error).toBe('');
  expect(update.state.file?.operationId).toBe('download');
});

it('checks website activity after download and again before launching the guide', async () => {
  const { service, readSites, update } = setup();
  readSites.mockResolvedValueOnce('running');
  await update.show();
  await update.download();
  expect(update.state.siteStatus).toBe('running');
  expect(service.open).not.toHaveBeenCalled();
  await update.openPackage('install');
  expect(service.open).not.toHaveBeenCalled();
  await update.openPackage('folder');
  expect(service.open).toHaveBeenCalledExactlyOnceWith('update', 'folder');

  await update.refreshSiteStatus();
  expect(update.state.siteStatus).toBe('clear');
  readSites.mockRejectedValueOnce(new Error('状态读取失败'));
  await update.openPackage('install');
  expect(update.state.siteStatus).toBe('unknown');
  expect(service.open).not.toHaveBeenCalledWith('update', 'install');

  await update.refreshSiteStatus();
  await update.openPackage('install');
  expect(service.open).toHaveBeenCalledWith('update', 'install');
});

it('offers the folder for a portable package without reading website activity', async () => {
  const { service, readSites, update } = setup({ ...installer, packageKind: 'zip', fileName: 'update.zip' });
  await update.show();
  await update.download();
  await update.openPackage('install');
  await update.openPackage('folder');
  expect(readSites).not.toHaveBeenCalled();
  expect(service.open).toHaveBeenCalledExactlyOnceWith('update', 'folder');
});

it('renders release notes as text and hides download and launch for an unverified package', async () => {
  const { update } = setup({ ...installer, notes: '<b>预览说明</b>', status: 'unavailable' });
  await update.show();
  const html = await renderToString(createSSRApp(ClientUpdateDialog, { update, preview: true }));
  expect(html).toContain('暂无可核验更新包。');
  expect(html).toContain('&lt;b&gt;预览说明&lt;/b&gt;');
  expect(html).not.toContain('确认下载');
  expect(html).not.toContain('退出并打开升级向导');
});

it('checks again after download and preserves the previous location without exposing actions for its old plan', async () => {
  const { service, update } = setup();
  await update.show();
  await update.download();
  service.check.mockResolvedValueOnce({ ...installer, status: 'unavailable', planId: undefined });
  await update.check();
  await update.openPackage('install');
  expect(service.check).toHaveBeenCalledTimes(2);
  expect(service.open).not.toHaveBeenCalled();
  const html = await renderToString(createSSRApp(ClientUpdateDialog, { update, preview: false }));
  expect(html).toContain('上次下载位置');
  expect(html).toContain('update.exe');
  expect(html).not.toContain('打开所在文件夹');
});
