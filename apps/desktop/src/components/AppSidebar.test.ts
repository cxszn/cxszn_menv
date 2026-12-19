import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { expect, it } from 'vitest';
import AppSidebar from './AppSidebar.vue';

it('shows the website badge only for running sites or an unknown status', async () => {
  const render = (runningSiteCount: number, statusUnknown = false) => renderToString(createSSRApp(AppSidebar, {
    activeView: 'overview', runningSiteCount, statusUnknown,
  }));
  expect(await render(0)).not.toContain('class="nav-count"');
  expect(await render(2)).toContain('2 个网站运行中');
  expect(await render(0, true)).toContain('网站状态未知');
});
