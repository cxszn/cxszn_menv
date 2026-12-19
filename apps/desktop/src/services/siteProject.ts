import type { PhpIniProject, PhpSite, PhpSiteInspection, RuntimeRecord } from '../types/runtime';
import { phpSitePathKey } from './phpSiteFields';

const blockedWebPorts = new Set([
  1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566,
  6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080,
]);

export function isBlockedWebPort(port: number): boolean {
  return blockedWebPorts.has(port);
}

export const frameworkLabels: Record<string, string> = {
  laravel: 'Laravel',
  thinkphp: 'ThinkPHP',
  symfony: 'Symfony',
  yii2: 'Yii2',
  codeigniter: 'CodeIgniter',
  wordpress: 'WordPress',
  php: '普通 PHP',
  custom: '自定义',
};

export type PhpVersionIni = Pick<PhpSiteInspection, 'versionIniPath' | 'versionIniExists'>;

export function editablePhpProjectIni({ docroot, project }: Pick<PhpSite, 'docroot' | 'project'>): PhpIniProject | undefined {
  if (project?.iniMode !== 'custom' || !project.iniPath) return;
  const { projectRoot, runDirectory } = project;
  const root = phpSitePathKey(projectRoot);
  const relative = phpSitePathKey(runDirectory);
  if (phpSitePathKey(project.iniPath) === root + '\\.cxszn_menv\\php.ini'
    && relative && !relative.split('\\').includes('..')
    && relative.split('\\')[0] !== '.cxszn_menv'
    && phpSitePathKey(docroot) === root + '\\' + relative) {
    return { projectRoot, runDirectory };
  }
}

export function phpVersionIniIsLegacy(runtime: Pick<RuntimeRecord, 'source' | 'path'> | undefined, report: PhpVersionIni | null) {
  return Boolean(runtime?.source === 'managed' && runtime.path && report?.versionIniExists && report.versionIniPath
    && phpSitePathKey(report.versionIniPath) !== phpSitePathKey(runtime.path.replace(/php\.exe$/i, 'php.ini')));
}

export function phpSiteProjectSettings(
  { docroot, project }: Pick<PhpSite, 'docroot' | 'project'>,
  runtime?: RuntimeRecord,
  versionIni: PhpVersionIni | null = null,
) {
  const framework = project?.framework ?? 'php';
  const serverMode = project?.serverMode ?? 'php';
  const iniMode = project?.iniMode ?? 'minimal';
  const laravel = serverMode === 'laravel' || (serverMode === 'auto' && framework === 'laravel');
  const serverLabel = laravel ? 'Laravel 开发服务器' : 'PHP 内置服务器';
  return {
    projectRoot: project?.projectRoot ?? docroot,
    runDirectory: project?.runDirectory ?? '.',
    frameworkLabel: frameworkLabels[framework] ?? frameworkLabels.custom,
    serverMode,
    serverLabel: serverMode === 'auto' ? `自动 → ${serverLabel}` : serverLabel,
    iniMode,
    iniLabel: iniMode === 'version' ? 'PHP 版本配置' : iniMode === 'minimal' ? '旧版最小配置' : '网站独立配置',
    iniPath: iniMode === 'version' ? versionIni?.versionIniPath ?? null : iniMode === 'custom' ? project?.iniPath ?? null : null,
    legacyIni: iniMode === 'version' && phpVersionIniIsLegacy(runtime, versionIni),
    thirdPartyIni: iniMode === 'version' && runtime && runtime.source !== 'managed',
    laravel,
  };
}
