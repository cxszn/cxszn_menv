import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { expect, it } from 'vitest';
import OverviewSites from './OverviewSites.vue';
import type { PhpServerState } from '../services/phpServer';

it('offers at most three live sites with ID-bound open, logs, stop and all-sites navigation', async () => {
  const sites = Array.from({ length: 4 }, (_, index): PhpServerState => ({
    serverId: `server-${index}`, runtimeId: 'removed-runtime', version: '8.3.14', name: `网站${index}`,
    executablePath: 'C:\\PHP\\php.exe', docroot: 'C:\\Sites', port: 8000 + index,
    endpoint: `http://127.0.0.1:${8000 + index}`, phase: 'running', error: '', diagnostic: index === 1,
  }));
  const html = await renderToString(createSSRApp(OverviewSites, { sites, error: '', loading: false }));
  expect(html).toContain('网站0');
  expect(html).toContain('网站2');
  expect(html).not.toContain('网站3');
  expect(html).toContain('aria-label="停止 网站0"');
  expect(html.match(/诊断模式/g)).toHaveLength(1);
  expect(html).toContain('本次未加载 php.ini');
  expect(html).toContain('查看全部');
  expect(html).not.toContain('新增');
});

it('shows refresh failure with retry instead of claiming an empty successful list', async () => {
  const html = await renderToString(createSSRApp(OverviewSites, { sites: [], error: '读取失败', loading: false }));
  expect(html).toContain('读取失败');
  expect(html).toContain('重试');
  expect(html).not.toContain('暂无运行中的网站');
});
