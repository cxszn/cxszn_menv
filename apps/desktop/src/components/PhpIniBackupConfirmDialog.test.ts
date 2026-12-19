import { createSSRApp } from 'vue';
import { renderToString } from 'vue/server-renderer';
import { describe, expect, it } from 'vitest';
import PhpIniBackupConfirmDialog from './PhpIniBackupConfirmDialog.vue';

describe('PHP configuration confirmation', () => {
  it('shows the source and target binding and initially focuses cancellation', async () => {
    const html = await renderToString(createSSRApp(PhpIniBackupConfirmDialog, {
      title: '保存 PHP 8.3.14 的 php.ini？',
      description: '保存前会备份当前配置。',
      sourcePath: 'C:\\PHP 8.3\\php.ini',
      sourceSha256: 'a'.repeat(64),
      targetPath: 'C:\\MEnv\\php-ini\\php.ini',
      confirmLabel: '确认保存',
    }));
    expect(html).toContain('C:\\PHP 8.3\\php.ini');
    expect(html).toContain('a'.repeat(64));
    expect(html).toContain('C:\\MEnv\\php-ini\\php.ini');
    expect(html).toMatch(/<button[^>]*autofocus[^>]*>取消<\/button>/);
  });

  it('locks both actions while applying, including when creating an ini without a source', async () => {
    const html = await renderToString(createSSRApp(PhpIniBackupConfirmDialog, {
      title: '保存 PHP 8.3.14 的 php.ini？',
      description: '在 MEnv 创建版本专属配置。',
      confirmLabel: '保存中…',
      busy: true,
    }));
    expect(html).not.toContain('源文件 SHA-256');
    expect(html.match(/<button[^>]*disabled/g)).toHaveLength(2);
    expect(html).toContain('保存中…');
  });

  it('shows both locations and leaves migration disabled until a choice is made', async () => {
    const html = await renderToString(createSSRApp(PhpIniBackupConfirmDialog, {
      title: '核对旧版 php.ini',
      description: '请选择保留哪份配置。',
      targetPath: 'C:\\PHP\\php.ini',
      legacyPath: 'C:\\MEnv\\php-ini\\php.ini',
      confirmLabel: '查看迁移计划',
      confirmDisabled: true,
    }));
    expect(html).toContain('C:\\PHP\\php.ini');
    expect(html).toContain('C:\\MEnv\\php-ini\\php.ini');
    expect(html).toMatch(/<button[^>]*disabled[^>]*>查看迁移计划<\/button>/);
    expect(html).toMatch(/<button[^>]*autofocus[^>]*>取消<\/button>/);
  });

  it('identifies the version configuration copied into the project', async () => {
    const html = await renderToString(createSSRApp(PhpIniBackupConfirmDialog, {
      title: '创建网站独立配置？',
      description: '从当前 PHP 版本的配置复制。',
      sourceLabel: '复制来源（版本配置）',
      sourcePath: 'C:\\PHP\\php.ini',
      targetPath: 'C:\\Website\\.cxszn_menv\\php.ini',
      confirmLabel: '确认创建',
    }));
    expect(html).toMatch(/<dt[^>]*>复制来源（版本配置）<\/dt>/);
    expect(html).toContain('C:\\PHP\\php.ini');
    expect(html).toContain('C:\\Website\\.cxszn_menv\\php.ini');
  });
});
