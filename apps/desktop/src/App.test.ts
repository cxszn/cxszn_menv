import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { expect, it } from 'vitest';
import App from './App.vue';

it('provides the overview, environment, saved websites and activity workspace', async () => {
  const html = await renderToString(createSSRApp(App));
  expect(html).toContain('aria-label="总览"');
  expect(html).toContain('aria-label="环境管理"');
  expect(html).toContain('aria-label="网站管理"');
  expect(html).toContain('aria-label="活动日志"');
  expect(html).not.toContain('aria-label="终端"');
  expect(html).not.toContain('aria-label="打开设置"');
});
