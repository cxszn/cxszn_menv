import { Channel } from '@tauri-apps/api/core';
import { version } from '../../package.json';
import { callNative, isTauriRuntime, TauriRuntimeError } from './tauriRuntimeService';

export type ClientUpdateInfo = {
  currentVersion: string;
  version: string;
  prerelease: boolean;
  notes: string;
  status: 'current' | 'available' | 'unavailable';
  reason?: string;
  packageKind: 'installer' | 'zip';
  planId?: string;
  fileName?: string;
  sizeBytes?: number;
  sha256?: string;
};

export type ClientUpdateDownload = { path: string; operationId: string };
export type ClientUpdateService = {
  check(): Promise<ClientUpdateInfo>;
  download(planId: string, onProgress: (received: number) => void): Promise<ClientUpdateDownload>;
  cancel(planId: string): Promise<void>;
  open(planId: string, action: 'install' | 'folder'): Promise<void>;
};

type Approval = { planId: string; idempotencyKey: string; token: string };

export function createClientUpdateService(): ClientUpdateService {
  if (!isTauriRuntime()) return preview();
  const pending: Partial<Record<'download' | 'install', Approval>> = {};
  let generation = 0;
  async function apply<T>(action: 'download' | 'install', planId: string, progress?: Channel<number>): Promise<T> {
    const started = generation;
    let approval = pending[action];
    if (approval?.planId !== planId) {
      const idempotencyKey = crypto.randomUUID();
      const token = await callNative<string>('confirm_client_update', { planId, action, idempotencyKey });
      if (generation !== started) throw new Error('已取消下载。');
      approval = { planId, token, idempotencyKey };
      pending[action] = approval;
    }
    try {
      const result = await callNative<T>(action + '_client_update', { ...approval, ...(progress ? { progress } : {}) });
      delete pending[action];
      return result;
    } catch (error) {
      // Keep the same operation key only when IPC lost a reply.
      if (error instanceof TauriRuntimeError) delete pending[action];
      throw error;
    }
  }
  return {
    check() {
      ++generation;
      delete pending.download;
      delete pending.install;
      return callNative<ClientUpdateInfo>('check_client_update');
    },
    download(planId, onProgress) {
      const progress = new Channel<number>();
      progress.onmessage = onProgress;
      return apply<ClientUpdateDownload>('download', planId, progress);
    },
    cancel(planId) {
      ++generation;
      delete pending.download;
      return callNative<void>('cancel_client_update', { planId });
    },
    open(planId, action) {
      return action === 'install'
        ? apply<void>('install', planId)
        : callNative<void>('open_client_update_folder', { planId });
    },
  };
}

function preview(): ClientUpdateService {
  const sizeBytes = 8 * 1024 * 1024;
  let cancelled = false;
  const next = version.replace(/\d+$/, (n) => String(Number(n) + 1));
  const fileName = `cxszn_menv_${next}_x64-setup.exe`;
  return {
    async check() {
      return {
        currentVersion: version, version: next, prerelease: true, status: 'available', packageKind: 'installer',
        notes: '界面预览使用模拟数据，不会下载文件或运行安装程序。', fileName, sizeBytes, planId: 'preview',
      };
    },
    async download(_id, onProgress) {
      cancelled = false;
      for (let i = 1; i <= 24; i++) {
        await new Promise((resolve) => setTimeout(resolve, 120));
        if (cancelled) throw new Error('已取消下载。');
        onProgress(Math.round(sizeBytes * i / 24));
      }
      return { path: '模拟下载目录\\' + fileName, operationId: 'preview' };
    },
    async cancel() { cancelled = true; },
    async open() { throw new Error('浏览器预览无法打开本机文件夹或升级向导。'); },
  };
}
