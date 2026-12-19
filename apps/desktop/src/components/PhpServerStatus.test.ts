import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { expect, it } from 'vitest';
import type { PhpServerState } from '../services/phpServer';
import PhpServerStatus from './PhpServerStatus.vue';

const running: PhpServerState = {
  serverId: 'first', runtimeId: 'php-1', name: '商城', version: '8.3.14', phase: 'running',
  docroot: 'C:\\Sites\\Shop\\public', executablePath: 'C:\\PHP\\php.exe',
  endpoint: 'http://127.0.0.1:8000', port: 8000, pid: 801, error: '',
};
const exited: PhpServerState = {
  ...running, serverId: 'second', endpoint: 'http://127.0.0.1:8001',
  port: 8001, pid: 802, phase: 'exited', error: '网站进程已退出，详见日志。',
};

const render = (sites: PhpServerState[], expanded: boolean) => renderToString(createSSRApp(PhpServerStatus, {
  sites, expanded, statusError: '', preview: false, refreshing: false, runtimesLoaded: true,
  focusedIds: new Set<string>(), canRetry: () => true,
}));

it('keeps one website visible and its complete path keyboard accessible', async () => {
  const html = await render([running], false);
  expect(html).not.toContain('aria-expanded');
  expect(html).not.toContain('display:none');
  expect(html).toContain('aria-label="停止 商城（端口 8000）"');
  expect(html).toMatch(/<code tabindex="0" class="php-site-path"[^>]*>C:\\Sites\\Shop\\public<\/code>/);
});

it('summarizes the collapsed collection and keeps recovery controls bound to the exited site', async () => {
  const collapsed = await render([running, exited], false);
  expect(collapsed).toContain('aria-expanded="false"');
  expect(collapsed).toContain('运行中 1');
  expect(collapsed).toContain('异常 1');
  expect(collapsed).toContain('display:none');

  const expanded = await render([running, exited], true);
  expect(expanded).toContain('aria-expanded="true"');
  expect(expanded).toContain('网站进程已退出');
  expect(expanded).toContain('aria-label="重试 商城（端口 8001）"');
  expect(expanded).toContain('aria-label="清除 商城（端口 8001）的记录"');
  expect(expanded).not.toContain('aria-label="停止 商城（端口 8001）"');
});
