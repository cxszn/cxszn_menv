import phpCatalog from '../../../../catalog/manifests/php-windows-official.json';
import { getPhpIniExtensions, togglePhpIniExtension } from './phpIni';
import { phpSiteName, phpSitePathKey } from './phpSiteFields';
import { frameworkLabels, isBlockedWebPort } from './siteProject';
import { canUpgradeTo, comparePhpVersions, latestPhpUpgrade, matchesPhpArtifact, phpBuildKey, previousPhpUpgradeRuntime, supportsBundledComposer } from './phpVersions';
import { TauriRuntimeError } from './tauriRuntimeService';
import { isLegacyManagedPhpPath, managedPhpPath, manualPhpPath } from '../types/runtime';
import type {
  ActivityEntry,
  EnvironmentSnapshot,
  PhpChangeAction,
  PhpCommandChange,
  PhpExtensionAction,
  PhpExtensionBinding,
  PhpExtensionMigration,
  PhpExtensionOption,
  PhpExtensionPlan,
  PhpFileAction,
  PhpFilePlan,
  PhpHistoryEntry,
  PhpIniProject,
  PhpIniResult,
  PhpServerInfo,
  PhpSite,
  PhpSiteExtensionRequirement,
  PhpSiteInspection,
  PhpSiteInspectionInput,
  PhpSiteProject,
  PhpSitePlan,
  PhpUpgradePlan,
  RuntimeCatalogArtifact,
  RuntimeInstallPlan,
  RuntimeRegistrationPlan,
  RuntimeRecord,
  RuntimeService,
} from '../types/runtime';

const now = () => new Date().toISOString();
const appData = 'C:\\Users\\Developer\\AppData\\Local\\cxszn-menv';
const clientDirectory = 'R:\\MEnv';
const managedDirectory = (version: string) => clientDirectory + '\\env\\php\\' + version;
const installedId = (version: string, ts = 'nts') => 'php-' + version + '-x64-' + ts;
const previewSitesKey = 'cxszn-menv-preview-php-sites';
const legacyIniPath = (executable: string) => appData + '\\php-ini\\' + executable[0] + '\\' + executable.slice(3) + '\\php.ini';
const exampleSiteIni = 'C:\\Projects\\site-config\\php.ini';
const defaultIni = ';extension=mbstring\r\n;zend_extension=opcache\r\n';
const bundledExtensions = ['curl', 'fileinfo', 'mbstring', 'opcache', 'openssl', 'pdo_mysql', 'sodium', 'zip'];
const previewExtensionVersions = { redis: '6.3.0', xdebug: '3.5.3', igbinary: '3.2.16', apcu: '5.1.28', mongodb: '2.6.0', imagick: '3.8.1', memcached: null, yaml: '2.3.0' };
const extensionFileName = (name: string) => `php_${name}.dll`;
const previewExtensionId = (name: string, version: string, build: string) => `${name}-${version}-${build}`;
const projectIniPath = (projectRoot: string) => projectRoot + '\\.cxszn_menv\\php.ini';
const protectedSiteDirectories = new Set([
  'app', 'application', 'backup', 'backups', 'bootstrap', 'cache', 'config', 'configs', 'configuration',
  'database', 'logs', 'node_modules', 'private', 'runtime', 'secrets', 'src', 'storage', 'tests', 'vendor',
]);
const protectedSiteAncestors = new Set(['.git', '.svn', '.hg', '.cxszn_menv', 'vendor', 'node_modules']);

function phpDirectory(executable: string) {
  return executable.replace(/[\\/][^\\/]+$/, '');
}

function phpIniPath(executable: string) {
  return phpDirectory(executable) + '\\php.ini';
}

async function iniSha256(content: string) {
  const digest = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(content));
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function directoriesOverlap(first: string, second: string) {
  const a = phpSitePathKey(first);
  const b = phpSitePathKey(second);
  return a === b || a.startsWith(b + '\\') || b.startsWith(a + '\\');
}

function webError(message: string, code = 'PLATFORM_ERROR', retryable = false) {
  return new TauriRuntimeError({ code, message, retryable, next_actions: [] });
}

const initialRuntimes: RuntimeRecord[] = [
  {
    id: 'php-8.3-x64-nts',
    family: 'php',
    name: 'PHP',
    version: '8.3.14',
    availability: 'managed',
    activation: 'active',
    health: 'healthy',
    operation: 'idle',
    architecture: 'x64',
    path: appData + '\\versions\\php\\8.3.14\\x86_64\\php.exe',
    source: 'managed',
    lastCheckedAt: '刚刚',
    detail: 'NTS · 已通过 php -n -v 检查',
    ts: 'nts',
  },
  {
    id: 'php-8.2-x64-nts',
    family: 'php',
    name: 'PHP',
    version: '8.2.26',
    availability: 'managed',
    activation: 'disabled',
    health: 'healthy',
    operation: 'idle',
    architecture: 'x64',
    path: managedDirectory('8.2.26') + '\\php.exe',
    source: 'managed',
    lastCheckedAt: '今天 09:41',
    detail: 'NTS · 已通过 php -n -v 检查',
    ts: 'nts',
  },
  {
    id: 'php-7.4-x64-ts',
    family: 'php',
    name: 'PHP',
    version: '7.4.33',
    availability: 'detected-unmanaged',
    activation: 'disabled',
    health: 'warning',
    operation: 'idle',
    architecture: 'x64',
    path: 'D:\\DevTools\\php-7.4.33\\php.exe',
    source: 'detected-unmanaged',
    lastCheckedAt: '今天 09:41',
    detail: 'TS · 外部路径 · EOL',
    eol: true,
    ts: 'ts',
  },
  {
    id: 'python-3.12-x64',
    family: 'python',
    name: 'Python',
    version: '3.12.7',
    availability: 'detected-unmanaged',
    activation: 'disabled',
    health: 'warning',
    operation: 'idle',
    architecture: 'x64',
    path: 'C:\\Users\\Developer\\AppData\\Local\\Programs\\Python\\Python312\\python.exe',
    source: 'detected-unmanaged',
    lastCheckedAt: '今天 09:41',
    detail: '外部安装 · 仅当前环境可用',
  },
];

const initialActivities: ActivityEntry[] = [
  {
    id: 'activity-1',
    occurredAt: '刚刚',
    title: 'PHP 8.3 已启用',
    detail: '用户级 shim 已指向 PHP 8.3.14 · 新终端生效',
    tone: 'success',
  },
  {
    id: 'activity-2',
    occurredAt: '今天 09:41',
    title: '扫描发现 4 个环境',
    detail: '检测仅读，未接管外部安装',
    tone: 'neutral',
  },
  {
    id: 'activity-3',
    occurredAt: '昨天 18:26',
    title: 'PHP 7.4 标记为 legacy',
    detail: '该版本已停止上游安全维护',
    tone: 'warning',
  },
];

// Browser preview only. Installation authority stays with the native signed catalog.
const initialPhpCatalog: RuntimeCatalogArtifact[] = phpCatalog.artifacts
  .filter((entry) => entry.arch === 'x86_64' && entry.thread_safety === 'nts' && entry.lifecycle !== 'revoked')
  .map((entry) => ({
    artifactId: entry.artifact_id,
    family: 'php',
    version: entry.version,
    architecture: 'x64',
    threadSafety: 'nts',
    lifecycle: entry.flags.legacy ? 'eol' : 'supported',
    legacy: entry.flags.legacy,
    archival: entry.flags.archival,
    available: true,
    installed: false,
    fileName: entry.file_name,
    sizeBytes: entry.size_bytes,
  }));

export function createMockRuntimeService(
  siteStorage: Pick<Storage, 'getItem' | 'setItem'> | undefined = typeof window === 'undefined' ? undefined : window.sessionStorage,
): RuntimeService {
  const plans = new Map<string, { action: PhpChangeAction; runtime: RuntimeRecord; phpCommands: PhpCommandChange }>();
  const installPlans = new Map<string, RuntimeInstallPlan>();
  const cancelledInstallPlans = new Set<string>();
  const completedInstallPlans = new Set<string>();
  const registerPlans = new Map<string, RuntimeRecord>();
  const iniBackupPlans = new Map<string, PhpIniResult>();
  const iniSavePlans = new Map<string, { source: PhpIniResult; content: string }>();
  const iniFiles = new Map([
    [managedDirectory('8.2.26') + '\\php.ini', defaultIni],
    [legacyIniPath(managedDirectory('8.2.26') + '\\php.exe'), defaultIni + 'memory_limit=256M\r\n'],
    ['D:\\DevTools\\php-7.4.33\\php.ini', defaultIni + 'memory_limit=128M\r\n'],
  ]);
  const projectIniFiles = new Map<string, string>();
  const extensionPlans = new Map<string, { runtimeId: string; plan: PhpExtensionPlan }>();
  const installedExtensions = new Map<string, Record<string, string>>([
    [initialRuntimes[0]!.path!, { redis: '6.1.0' }],
  ]);
  const filePlans = new Map<string, { action: PhpFileAction; runtime: RuntimeRecord; plan: PhpFilePlan }>();
  const unregisteredPhp = new Map<string, RuntimeRecord>();
  const upgradePlans = new Map<string, {
    plan: PhpUpgradePlan;
    source: RuntimeRecord;
    target: RuntimeRecord;
    pathLease: EnvironmentSnapshot['pathLease'];
    configPath: string;
    configContent: string | undefined;
    extensionInventory: Record<string, string> | undefined;
  }>();
  const phpHistory: PhpHistoryEntry[] = [];
  const phpProcesses = new Map<string, { server: PhpServerInfo; createdAt: string }>();
  const phpServerLogs = new Map<string, string>();
  const sitePlans = new Map<string, { plan: PhpSitePlan; previous: PhpSite | undefined; remove: boolean; allowDuplicate: boolean }>();
  let phpSites: PhpSite[] = JSON.parse(siteStorage?.getItem(previewSitesKey) ?? '[]');
  let nextMockPid = 1;
  let snapshot: EnvironmentSnapshot = {
    platform: 'windows',
    platformLabel: 'Windows 11 · 当前用户',
    pathLease: { enabled: true, runtimeId: 'php-8.3-x64-nts', phpCommands: {
      php: 'php-8.3-x64-nts', php83: 'php-8.3-x64-nts', composer: 'php-8.3-x64-nts', composer83: 'php-8.3-x64-nts',
    } },
    runtimes: structuredClone(initialRuntimes),
    activities: structuredClone(initialActivities),
    lastScanAt: '今天 09:41',
    phpHistory,
  };

  function recordBackup(planId: string, content: string) {
    const path = appData + '\\backups\\php-ini\\' + planId + '.php.ini.bak';
    iniFiles.set(path, content);
    return path;
  }

  function iniRuntime(runtimeId: string) {
    const runtime = snapshot.runtimes.find((candidate) => candidate.id === runtimeId);
    if (!runtime) throw new Error('RUNTIME_NOT_FOUND');
    if (runtime.family !== 'php' || !runtime.path) throw new Error('RUNTIME_NOT_SUPPORTED');
    return { runtime, executable: runtime.path, targetPath: phpIniPath(runtime.path) };
  }

  function pendingLegacyIni(executable: string) {
    const path = legacyIniPath(executable);
    const content = iniFiles.get(path);
    return content === undefined ? null : { path, content };
  }

  function requireResolvedLegacyIni(executable: string) {
    if (pendingLegacyIni(executable)) throw new Error('请先在配置页处理旧版 php.ini。');
  }

  function requireCurrentIni(source: PhpIniResult) {
    const { executable, runtime, targetPath: versionPath } = iniRuntime(source.runtimeId);
    const targetPath = source.project ? projectIniTarget(source.project) : versionPath;
    const content = source.path ? source.content : undefined;
    const current = source.project ? projectIniFiles.get(phpSitePathKey(targetPath)) : iniFiles.get(targetPath);
    const template = source.template && previewIniTemplate(executable, runtime, !!source.project);
    if (targetPath !== source.targetPath || current !== content
      || (source.template && (template?.path !== source.template.path || template.content !== source.template.content))) {
      throw new Error('PHP_INI_SOURCE_CHANGED');
    }
    return executable;
  }

  function effectiveVersionIni(executable: string, managed: boolean) {
    const path = phpIniPath(executable);
    const content = iniFiles.get(path);
    return content === undefined ? (managed ? pendingLegacyIni(executable) : null) : { path, content };
  }

  function extensionOptions(runtime: RuntimeRecord, executable: string): PhpExtensionOption[] {
    const build = phpBuildKey(runtime, runtime.ts);
    const supported = build && runtime.architecture === 'x64' && /^8\.[345]\./.test(runtime.version);
    const installed = installedExtensions.get(executable);
    const readOnly = !managedPhpPath(runtime) && !manualPhpPath(runtime);
    return Object.entries(previewExtensionVersions).map(([name, latest]) => {
      const version = installed?.[name] ?? null;
      const available = supported ? latest : null;
      return {
        name, fileName: extensionFileName(name), installed: version,
        installedArtifactId: version && build ? previewExtensionId(name, version, build) : null,
        available, artifactId: !readOnly && build && available ? previewExtensionId(name, available, build) : null,
        canUpgrade: !readOnly && version !== null && available !== null && comparePhpVersions(available, version) > 0,
        reason: readOnly ? '请先登记扫描发现的 PHP。' : available ? null
          : !latest ? '此扩展需要额外运行库，当前不提供一键安装。' : '模拟清单中没有适配此 PHP 构建的扩展包。',
      };
    });
  }

  function extensionFiles(executable: string) {
    return [...bundledExtensions, ...Object.keys(installedExtensions.get(executable) ?? {}).filter((name) => name !== 'imagick')].map(extensionFileName);
  }

  function privateExtensionDlls(executable: string) {
    return installedExtensions.get(executable)?.imagick ? [phpDirectory(executable) + '\\ext\\menv-imagick\\php_imagick.dll'] : [];
  }

  function extensionModules(runtime: RuntimeRecord, executable: string, content: string): { loaded: Record<string, string>; hadStartupDiagnostics: boolean } {
    const installed = installedExtensions.get(executable);
    const configured = getPhpIniExtensions(content, extensionFiles(executable), phpDirectory(executable) + '\\ext', privateExtensionDlls(executable))
      .filter(({ active }) => active > 0);
    return {
      loaded: { ...builtInExtensions(runtime), ...Object.fromEntries(configured
        .filter(({ fileName, customPath }) => fileName && !customPath)
        .map(({ name }) => [name, installed?.[name] ?? runtime.version])) },
      hadStartupDiagnostics: configured.some(({ fileName, customPath, active }) => !fileName || customPath || active > 1),
    };
  }

  function builtInExtensions(runtime: RuntimeRecord) {
    return Object.fromEntries(['bcmath', 'ctype', 'dom', 'filter', 'hash', 'json', 'pcre', 'pdo', 'session', 'tokenizer', 'xml']
      .map((name) => [name, runtime.version]));
  }

  function bindExtension(runtimeId: string, action: PhpExtensionAction, artifactId: string, externalConfirmed: boolean): PhpExtensionBinding {
    const { runtime, executable } = iniRuntime(runtimeId);
    const manual = Boolean(manualPhpPath(runtime));
    if (!manual && !managedPhpPath(runtime)) throw webError('请先登记扫描发现的 PHP。', 'RUNTIME_NOT_MANAGED');
    if (manual && !externalConfirmed) throw webError('请先确认修改第三方 PHP 安装。', 'CONFIRMATION_REQUIRED');
    const option = extensionOptions(runtime, executable).find((item) =>
      (action === 'uninstall' ? item.installedArtifactId : item.artifactId) === artifactId);
    if (!option || (action === 'install' && option.installed) || (action === 'upgrade' && !option.canUpgrade)) {
      throw webError('PHP 扩展的可用版本或安装状态已经变更。', 'STATE_CHANGED');
    }
    if (action === 'uninstall') {
      const config = effectiveVersionIni(executable, !manual);
      const siteIniPaths = [...phpSites, ...Array.from(phpProcesses.values(), ({ server }) => server)]
        .filter((site) => phpSitePathKey(site.executablePath) === phpSitePathKey(executable) && site.project?.iniMode === 'custom')
        .flatMap(({ project }) => project?.iniPath ? [phpSitePathKey(project.iniPath)] : []);
      const configs = [config?.content, ...siteIniPaths.map((path) => projectIniFiles.get(path))];
      if (configs.some((content) => getPhpIniExtensions(content ?? '', [option.fileName], phpDirectory(executable) + '\\ext')
        .some(({ name, active }) => name === option.name && active > 0))) {
        throw webError('PHP 或网站的 php.ini 仍在使用此扩展。', 'INVALID_PATH');
      }
    }
    return {
      action, artifactId, name: option.name,
      version: (action === 'uninstall' ? option.installed : option.available)!, previousVersion: option.installed,
      dllPath: phpDirectory(executable) + '\\ext\\' + (option.name === 'imagick' ? 'menv-imagick\\' : '') + option.fileName,
      phpBuild: phpBuildKey(runtime, runtime.ts)!,
      sourceIdentity: option.installedArtifactId ?? 'preview-absent', sha256: '0'.repeat(64),
      size: action === 'uninstall' ? 0 : 8192, manual,
      ...(option.name === 'imagick' ? { runtimeFileCount: 169, rootFileCount: 27, bundleSha256: '0'.repeat(64) } : {}),
    };
  }

  function previewIniTemplate(executable: string, runtime: RuntimeRecord, project: boolean) {
    if (project) return effectiveVersionIni(executable, runtime.source === 'managed');
    return runtime.version === 'unknown' ? null : { path: phpIniPath(executable) + '-development', content: defaultIni };
  }

  function runningPhpProcesses(executablePath: string) {
    const key = phpSitePathKey(executablePath);
    return [...phpProcesses.values()].filter(({ server }) => phpSitePathKey(server.executablePath) === key);
  }

  function checkPhpSitesForFileChange(
    action: PhpFileAction,
    executablePath: string,
    destination: string | null,
  ) {
    const overlaps = (docroot: string) => directoriesOverlap(docroot, phpDirectory(executablePath))
      || (destination !== null && directoriesOverlap(docroot, destination));
    const blocked = [...phpProcesses.values()].flatMap(({ server }) =>
      overlaps(server.project?.projectRoot ?? server.docroot)
        || (action === 'migrate' && phpSitePathKey(server.executablePath) === phpSitePathKey(executablePath))
        ? [`${server.name}（${server.endpoint}）`] : [],
    );
    if (blocked.length) {
      throw webError(`请先停止本地网站 ${blocked.join('、')} 再操作。`);
    }
    const saved = phpSites.filter(({ project, docroot }) => overlaps(project?.projectRoot ?? docroot));
    if (saved.length) {
      throw webError(`PHP 文件操作与已保存网站 ${saved.map(({ name }) => name).join('、')} 的根目录重叠。`);
    }
  }

  function stopPhpProcess(serverId: string) {
    if (!phpProcesses.delete(serverId)) throw webError('模拟 PHP 服务已停止。', 'PHP_SERVER_NOT_RUNNING');
    phpServerLogs.set(serverId, `${phpServerLogs.get(serverId)}\n模拟停止服务`);
  }

  function storeSites(sites: PhpSite[]) {
    siteStorage?.setItem(previewSitesKey, JSON.stringify(sites));
    phpSites = sites;
  }

  function getSite(siteId: string) {
    const site = phpSites.find(({ id }) => id === siteId);
    if (!site) throw webError('已找不到该网站配置。', 'PHP_SITE_NOT_FOUND');
    return site;
  }

  function runningSite(siteId: string) {
    return [...phpProcesses.values()].find(({ server }) => server.siteId === siteId)?.server;
  }

  function siteBindingProblem(site: PhpSite) {
    if (site.bindingRemoved) return '所绑定的 PHP 已移除，请重新选择 PHP。';
    const runtime = snapshot.runtimes.find(({ id }) => id === site.runtimeId);
    if (runtime?.family !== 'php' || !runtime.path || phpSitePathKey(runtime.path) !== phpSitePathKey(site.executablePath)
      || runtime.version !== site.version || runtime.health === 'error'
      || ['unsupported', 'invalid-path', 'not-installed'].includes(runtime.availability)) {
      return '所绑定的 PHP 不可用，请重新扫描或选择 PHP。';
    }
    return null;
  }

  function siteCanDiagnose(site: PhpSite) {
    const mode = site.project?.iniMode;
    return mode === 'version' || mode === 'custom';
  }

  function occupiedPorts(excludeSiteId: string | null) {
    return new Set([
      ...phpSites.filter(({ id }) => id !== excludeSiteId).map(({ port }) => port),
      ...[...phpProcesses.values()].filter(({ server }) => excludeSiteId === null || server.siteId !== excludeSiteId)
        .map(({ server }) => server.port),
    ]);
  }

  function requireFreePort(port: number, siteId: string | null) {
    if (occupiedPorts(siteId).has(port)) throw webError(`模拟端口 ${port} 已被占用。`, 'PHP_SERVER_PORT_IN_USE', true);
  }

  function sameSiteTarget(a: Pick<PhpSite, 'docroot' | 'executablePath'>, b: Pick<PhpSite, 'docroot' | 'executablePath'>) {
    return phpSitePathKey(a.docroot) === phpSitePathKey(b.docroot) && phpSitePathKey(a.executablePath) === phpSitePathKey(b.executablePath);
  }

  function checkSiteSave(site: PhpSite, previous: PhpSite | undefined, allowDuplicate: boolean) {
    const problem = siteBindingProblem(site);
    if (problem) throw webError(problem, 'PHP_SITE_BINDING_UNAVAILABLE');
    if (!allowDuplicate && (!previous || !sameSiteTarget(site, previous))) {
      const duplicate = phpSites.find((candidate) => candidate.id !== site.id && sameSiteTarget(site, candidate));
      if (duplicate) throw webError(`已保存网站「${duplicate.name}」，可另选端口建立网站。`, 'PHP_SITE_ALREADY_SAVED');
      const live = [...phpProcesses.values()].find(({ server }) => server.siteId !== site.id && sameSiteTarget(site, server));
      if (live) throw webError(`网站「${live.server.name}」正在运行，请明确选择另开端口。`, 'PHP_SITE_ALREADY_RUNNING');
    }
    requireFreePort(site.port, site.id);
  }

  function localPath(path: string) {
    const absolute = path.replaceAll('/', '\\').replace(/^\\\\\?\\/, '');
    const parts = absolute.slice(3).split('\\').filter((part) => part && part !== '.');
    return path.trim() === path && /^[a-z]:\\/i.test(absolute)
      && parts.length && !parts.some((part) => /[ .]$|[:\p{Cc}"<>|*?]/u.test(part))
      ? absolute.slice(0, 3) + parts.join('\\') : null;
  }

  function validatedSiteDirectory(path: string) {
    const directory = localPath(path);
    if (!directory) throw webError('请选择有效的本地网站根目录。');
    if (directory.split('\\').some((part) => protectedSiteAncestors.has(part.toLowerCase()))) {
      throw webError('不能将受保护的目录用作网站根目录。');
    }
    const executables = [
      ...snapshot.runtimes.filter(({ family }) => family === 'php').map(({ path }) => path),
      ...[...unregisteredPhp.values()].map(({ path }) => path),
      ...[...phpProcesses.values()].map(({ server }) => server.executablePath),
    ];
    if (directoriesOverlap(directory, clientDirectory) || directoriesOverlap(directory, appData)
      || executables.some((path) => path && directoriesOverlap(directory, phpDirectory(path)))) {
      throw webError('网站根目录不能与 PHP 安装目录、客户端目录或 MEnv 数据目录重叠。');
    }
    return directory;
  }

  function invalidPort(port: number) {
    if (!Number.isInteger(port) || port < 1024 || port > 65535) return '端口应为 1024–65535。';
    if (isBlockedWebPort(port)) return '浏览器限制访问端口 ' + port + '，请选择其他端口。';
    return null;
  }

  function knownSiteDirectories(excludeSavedId: string | null) {
    return [...phpSites.filter(({ id }) => id !== excludeSavedId), ...[...phpProcesses.values()].map(({ server }) => server)];
  }

  function checkServedIni(docroot: string, excludeSavedId: string | null) {
    if ([...projectIniFiles.keys()].some((path) => directoriesOverlap(docroot, path))
      || knownSiteDirectories(excludeSavedId).some(({ project }) => project?.iniPath && directoriesOverlap(docroot, project.iniPath))) {
      throw webError('运行目录包含已选用的网站独立 PHP 配置，请更换运行目录。');
    }
  }

  function customIniPathProblem(path: string, docroot: string, excludeSiteId: string | null) {
    if ([docroot, ...knownSiteDirectories(excludeSiteId).map((site) => site.docroot)]
      .some((directory) => directoriesOverlap(directory, path))) {
      return '网站独立 PHP 配置必须放在所有网站运行目录之外。';
    }
    if (directoriesOverlap(clientDirectory, path) || directoriesOverlap(appData, path)) {
      return '请在客户端和 MEnv 数据目录之外选择独立 .ini 文件。';
    }
    return null;
  }

  function projectIniTarget(project: PhpIniProject) {
    if (project.runDirectory === '.') throw webError('使用项目独立配置时，运行目录必须是项目的公开子目录。');
    const { projectRoot, docroot } = inspectPhpSiteProject({
      ...project, runtimeId: null, port: null, excludeSiteId: null, serverMode: 'php', iniMode: 'minimal', iniPath: null,
    });
    const target = projectIniPath(projectRoot);
    const problem = customIniPathProblem(target, docroot, null);
    if (problem) throw webError(problem);
    return target;
  }

  function inspectPhpSiteProject(input: PhpSiteInspectionInput, ignoreMissingIni = false): PhpSiteInspection {
    if (!['auto', 'php', 'laravel'].includes(input.serverMode)) {
      throw webError('请选择支持的网站启动方式。');
    }
    const projectRoot = validatedSiteDirectory(input.projectRoot);
    const name = projectRoot.split('\\').at(-1)!.toLowerCase();
    if (name.startsWith('.') || protectedSiteDirectories.has(name)) {
      throw webError('不能将受保护的目录用作网站项目根目录。');
    }
    // shortcut: preview fixtures are identified by folder names, native inspection reads actual project files.
    const framework = Object.keys(frameworkLabels).find((key) => key !== 'php' && name.includes(key)) ?? 'php';
    const recommended = ['laravel', 'thinkphp', 'symfony', 'codeigniter'].includes(framework) ? 'public'
      : framework === 'yii2' ? 'web' : '.';
    const runDirectory = input.runDirectory ?? recommended;
    if (runDirectory === '.' && recommended !== '.') {
      throw webError('框架项目根目录可能暴露源码和配置，请选择公开运行目录。');
    }
    if (runDirectory !== '.' && !runDirectory.split('/').every((part) => part && !part.startsWith('.')
      && !protectedSiteDirectories.has(part.toLowerCase()) && !/[ .]$|[\\:\p{Cc}"<>|*?]/u.test(part))) {
      throw webError('运行目录应为项目内的相对子目录。');
    }
    const docroot = runDirectory === '.' ? projectRoot : projectRoot + '\\' + runDirectory.replaceAll('/', '\\');
    checkServedIni(docroot, input.excludeSiteId);

    const runtime = snapshot.runtimes.find(({ id, family }) => id === input.runtimeId && family === 'php');
    const executable = runtime?.path;
    const versionIniPath = executable ? effectiveVersionIni(executable, runtime.source === 'managed')?.path ?? null : null;
    let iniProblem = null;
    let canCreateProjectIni = false;
    if (input.iniMode === 'custom') {
      const path = input.iniPath && localPath(input.iniPath);
      if (!path || !/\.ini$/i.test(path)) {
        iniProblem = '请选择有效的本机 .ini 文件。';
      } else {
        const key = phpSitePathKey(path);
        iniProblem = customIniPathProblem(path, docroot, input.excludeSiteId);
        const recommendedPath = key === phpSitePathKey(projectIniPath(projectRoot));
        const missingProjectIni = recommendedPath && !projectIniFiles.has(key);
        canCreateProjectIni = !iniProblem && missingProjectIni && !customIniPathProblem(path, docroot, null);
        if (!iniProblem && !ignoreMissingIni && (missingProjectIni || !recommendedPath && key.includes('missing-ini'))) {
          iniProblem = '无法读取选定的 php.ini。';
        }
      }
    } else if (input.iniPath !== null || !['version', 'minimal'].includes(input.iniMode)) {
      iniProblem = '请检查 PHP 配置来源，只有网站独立配置可指定 .ini 文件。';
    } else if (input.iniMode === 'version' && runtime && !versionIniPath && !ignoreMissingIni) {
      iniProblem = '所选 PHP 版本没有可加载的 php.ini。';
    }

    const laravel = framework === 'laravel';
    const composer = !['php', 'custom', 'wordpress'].includes(framework);
    const composerReady = composer ? !name.includes('missing-vendor') : null;
    const phpRequirement = laravel ? '^8.2' : null;
    const [major = NaN, minor = NaN] = runtime?.version.split('.').map(Number) ?? [];
    const phpCompatible = phpRequirement && Number.isInteger(major) ? major === 8 && minor >= 2 : null;
    const laravelRouter = laravel && composerReady && !name.includes('missing-router')
      ? projectRoot + '\\vendor\\laravel\\framework\\src\\Illuminate\\Foundation\\resources\\server.php' : null;
    const entry = name.includes('missing-entry') || runDirectory !== recommended ? null : 'index.php';
    const entryProblem = '运行目录缺少可识别的网站入口。';
    const hasFramework = !['php', 'custom'].includes(framework);
    const blockers = [
      ...(!entry && hasFramework ? [entryProblem] : []),
      ...(composerReady === false ? ['缺少 Composer 依赖，请先在项目中安装。'] : []),
      ...(phpCompatible === false ? ['所选 PHP 版本不符合项目要求 ' + phpRequirement + '。'] : []),
      ...((input.serverMode === 'laravel' || input.serverMode === 'auto' && laravel)
        && (!laravelRouter || runDirectory !== 'public') ? ['Laravel 启动需要 public 目录及框架提供的路由文件。'] : []),
    ];
    const portProblem = input.port === null ? null : invalidPort(input.port)
      ?? (occupiedPorts(input.excludeSiteId).has(input.port) ? '模拟端口 ' + input.port + ' 已被占用。' : null);
    return {
      projectRoot, framework, runDirectory, directories: [...new Set(['.', recommended, runDirectory])],
      docroot, entry, phpRequirement, phpCompatible, composerReady, laravelRouter,
      warnings: !entry && !hasFramework ? [entryProblem] : [],
      blockers, versionIniPath, versionIniExists: versionIniPath !== null, portProblem, iniProblem,
      ...(canCreateProjectIni ? { canCreateProjectIni } : {}),
    };
  }

  function validatedSiteInput(
    input: Parameters<RuntimeService['startPhpServer']>[0] & { project?: PhpSiteProject | null },
    siteId: string | null,
    starting = false,
    diagnostic = false,
  ) {
    const runtime = snapshot.runtimes.find(({ id }) => id === input.runtimeId);
    if (runtime?.family !== 'php' || !runtime.path) throw new Error('RUNTIME_NOT_FOUND');
    if (runtime.health === 'error' || ['unsupported', 'invalid-path', 'not-installed'].includes(runtime.availability)) {
      throw webError('所选 PHP 不可用，请重新扫描并检查版本。');
    }
    if (input.host !== '127.0.0.1' && input.host !== 'localhost') {
      throw webError('仅允许在本机启动 PHP 服务。');
    }
    const portProblem = invalidPort(input.port);
    if (portProblem) throw webError(portProblem);
    const docroot = validatedSiteDirectory(input.docroot);
    const { project } = input;
    if (project) {
      if (!Object.hasOwn(frameworkLabels, project.framework)) throw webError('请选择支持的网站框架。');
      const report = inspectPhpSiteProject({ ...project, runtimeId: runtime.id, port: input.port, excludeSiteId: siteId }, diagnostic);
      if (phpSitePathKey(report.docroot) !== phpSitePathKey(docroot)) {
        throw webError('网站目录与项目运行目录不一致。');
      }
      if (report.iniProblem) throw webError(report.iniProblem);
      if (starting && report.blockers.length) throw webError(report.blockers.join(' '));
    } else {
      checkServedIni(docroot, siteId);
    }
    if (input.name !== undefined && (!input.name.trim() || [...input.name].length > 80 || /\p{Cc}/u.test(input.name))) {
      throw webError('网站名称应包含 1–80 个字符且不能包含控制字符。');
    }
    return {
      runtimeId: runtime.id, executablePath: runtime.path, version: runtime.version,
      docroot, name: input.name?.trim() ?? phpSiteName(docroot), port: input.port,
      ...(project ? { project: { ...project } } : {}),
    };
  }

  function startPhpServer(input: Parameters<typeof validatedSiteInput>[0], siteId: string | null = null, expectedServerId?: string | null) {
    const diagnostic = expectedServerId !== undefined;
    const details = validatedSiteInput({ ...input, project: siteId === null ? null : input.project ?? null }, siteId, true, diagnostic);
    const duplicate = siteId ? runningSite(siteId) : !input.allowDuplicate
      ? runningPhpProcesses(details.executablePath).find(({ server }) => sameSiteTarget(details, server))?.server : undefined;
    if (diagnostic && ((duplicate?.serverId ?? null) !== expectedServerId || duplicate?.diagnostic)) {
      throw webError('网站运行实例已变更，请刷新后重试。', 'PLAN_STALE', true);
    }
    if (duplicate && !diagnostic) {
      throw new TauriRuntimeError({
        code: 'PHP_SITE_ALREADY_RUNNING', server_id: duplicate.serverId, retryable: false, next_actions: [],
        message: `网站 ${duplicate.name} 已在 ${duplicate.endpoint} 运行。`,
      });
    }
    requireFreePort(details.port, siteId);
    if (duplicate) stopPhpProcess(duplicate.serverId);
    const pid = nextMockPid++;
    const serverId = `mock-php-server-${pid}`;
    const endpoint = `127.0.0.1:${details.port}`;
    const server = {
      ...details, serverId, endpoint, pid, ...(siteId ? { siteId } : {}),
      ...(diagnostic ? { diagnostic } : {}),
      logPath: `%LOCALAPPDATA%\\cxszn-menv\\logs\\php-server\\${serverId}.log`,
    };
    phpProcesses.set(serverId, { server, createdAt: String(Date.now()) });
    phpServerLogs.set(serverId, `模拟启动 PHP ${details.version}${diagnostic ? ' -n' : ''} · ${endpoint}`);
    return structuredClone(server);
  }

  return {
    async getSnapshot() {
      return structuredClone(snapshot);
    },

    async scan() {
      const checkedAt = now();
      const runtimes = [
        ...snapshot.runtimes,
        ...[...unregisteredPhp.values()].filter(({ id }) => !snapshot.runtimes.some((candidate) => candidate.id === id)),
      ];
      snapshot = {
        ...snapshot,
        lastScanAt: checkedAt,
        runtimes: runtimes.map((runtime) => ({ ...runtime, lastCheckedAt: '刚刚' })),
        activities: [
          {
            id: `activity-${Date.now()}`,
            occurredAt: '刚刚',
            title: '环境扫描完成',
            detail: `发现 ${runtimes.length} 个候选环境 · 未修改系统配置`,
            tone: 'success',
          },
          ...snapshot.activities,
        ],
      };
      return structuredClone(snapshot);
    },

    async planPhpChange(action, runtimeId) {
      const runtime = snapshot.runtimes.find((candidate) => candidate.id === runtimeId);
      if (!runtime) throw new Error('RUNTIME_NOT_FOUND');
      if (runtime.family !== 'php') throw new Error('RUNTIME_NOT_SUPPORTED');
      if (action !== 'enable' && runtime.activation !== 'active') throw new Error('RUNTIME_NOT_ENABLED');
      const version = /^(\d+)\.(\d+)/.exec(runtime.version);
      if (!version) throw new Error('PHP_VERSION_UNKNOWN');

      const command = `php${version[1]}${version[2]}`;
      const previousDefaultId = snapshot.pathLease.runtimeId;
      let defaultId = previousDefaultId;
      const currentId = snapshot.pathLease.phpCommands?.[command];
      const replacedRuntimeId = action === 'enable' && currentId !== runtimeId ? currentId ?? null : null;
      if (action === 'disable' && previousDefaultId === runtimeId) defaultId = null;
      if (action === 'set-default' || (action === 'enable' && (!snapshot.pathLease.enabled || (replacedRuntimeId && replacedRuntimeId === previousDefaultId)))) defaultId = runtimeId;
      const bindings = { ...snapshot.pathLease.phpCommands };
      if (action === 'enable') {
        bindings[command] = runtimeId;
        if (supportsBundledComposer(runtime.version)) bindings[command.replace('php', 'composer')] = runtimeId;
        else delete bindings[command.replace('php', 'composer')];
      }
      if (action === 'disable') {
        for (const name of Object.keys(bindings)) if (bindings[name] === runtimeId) delete bindings[name];
      }
      if (action !== 'disable') {
        if (defaultId) bindings.php = defaultId;
        else delete bindings.php;
        const defaultRuntime = snapshot.runtimes.find(({ id }) => id === defaultId);
        if (defaultRuntime && supportsBundledComposer(defaultRuntime.version)) bindings.composer = defaultRuntime.id;
        else delete bindings.composer;
      }
      const phpCommands = { command, replacedRuntimeId, previousDefaultId, defaultId, bindings };
      const planId = `plan-${crypto.randomUUID()}`;
      plans.set(planId, { action, runtime, phpCommands });
      return { planId, phpCommands };
    },

    async applyPhpChange(planId) {
      const plan = plans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      plans.delete(planId);
      const { action, runtime: target, phpCommands: { command, replacedRuntimeId, defaultId, bindings: phpCommands = {} } } = plan;
      const actionLabel = { enable: '启用', disable: '禁用', 'set-default': '设为默认 php' }[action];
      snapshot = {
        ...snapshot,
        pathLease: { enabled: Object.keys(phpCommands).length > 0, runtimeId: defaultId, phpCommands },
        runtimes: snapshot.runtimes.map((runtime) => {
          if (runtime.id === replacedRuntimeId || (runtime.id === target.id && action === 'disable')) {
            return { ...runtime, activation: 'disabled' };
          }
          if (runtime.id === target.id && action === 'enable') return { ...runtime, activation: 'active' };
          return runtime;
        }),
        activities: [
          {
            id: `activity-${Date.now()}`,
            occurredAt: '刚刚',
            title: `${actionLabel} PHP ${target.version}`,
            detail: action === 'set-default' ? 'MEnv 默认 php 已更新' : `${command} · 当前用户环境`,
            tone: 'success',
          },
          ...snapshot.activities,
        ],
      };
    },

    cancelPhpChange(planId) {
      plans.delete(planId);
    },

    async planPhpFiles(action, runtimeId, manualRemoval) {
      const runtime = snapshot.runtimes.find((candidate) => candidate.id === runtimeId);
      if (!runtime) throw new Error('RUNTIME_NOT_FOUND');
      const path = manualRemoval ? (action === 'uninstall' && manualPhpPath(runtime)) : managedPhpPath(runtime);
      if (!path) throw new Error('RUNTIME_NOT_MANAGED');
      if (action === 'migrate' && !isLegacyManagedPhpPath(path)) throw new Error('PHP_NOT_LEGACY');

      const destinationDirectory = action === 'migrate' ? managedDirectory(runtime.version) : null;
      if (manualRemoval !== 'unregister') {
        checkPhpSitesForFileChange(action, path, destinationDirectory);
        requireResolvedLegacyIni(path);
      }
      if (destinationDirectory) requireResolvedLegacyIni(destinationDirectory + '\\php.exe');
      if (destinationDirectory && snapshot.runtimes.some((candidate) => candidate.path === destinationDirectory + '\\php.exe')) {
        throw new Error('VERSION_EXISTS');
      }
      const planId = 'files-plan-' + crypto.randomUUID();
      const previousDefaultId = snapshot.pathLease.runtimeId;
      const nextRuntimeId = destinationDirectory ? installedId(runtime.version, runtime.ts) : null;
      const bindings = { ...snapshot.pathLease.phpCommands };
      const commands = Object.keys(bindings).filter((name) => bindings[name] === runtimeId);
      for (const name of commands) {
        if (nextRuntimeId) bindings[name] = nextRuntimeId;
        else delete bindings[name];
      }
      const command = commands.find((name) => /^php\d\d$/.test(name));
      const defaultId = previousDefaultId === runtimeId ? nextRuntimeId : previousDefaultId;
      const phpCommands = command ? { command, previousDefaultId, defaultId, bindings } : undefined;
      const plan: PhpFilePlan = {
        planId,
        phpFiles: {
          installDirectory: phpDirectory(path),
          destinationDirectory,
          iniPath: manualRemoval !== 'unregister' && iniFiles.has(phpIniPath(path)) ? phpIniPath(path) : null,
          backupPaths: [],
          journalPath: null,
          sourceIdentity: path,
          ...(action === 'uninstall' ? {
            processes: manualRemoval === 'unregister' ? [] : runningPhpProcesses(path).map(({ server, createdAt }) => ({
              pid: server.pid, executable: 'php.exe', createdAt,
            })),
          } : {}),
          ...(manualRemoval ? { manualRemoval } : {}),
        },
        ...(phpCommands ? { phpCommands } : {}),
      };
      filePlans.set(planId, { action, runtime, plan });
      return structuredClone(plan);
    },

    async applyPhpFiles(planId) {
      const planned = filePlans.get(planId);
      if (!planned) throw new Error('PLAN_REQUIRED');
      filePlans.delete(planId);
      const { action, runtime, plan: { phpFiles, phpCommands } } = planned;
      const { id, version } = runtime;
      const destination = phpFiles.destinationDirectory;
      if (!snapshot.runtimes.includes(runtime)) throw new Error('STATE_CHANGED');
      if (phpFiles.manualRemoval !== 'unregister') {
        checkPhpSitesForFileChange(action, phpFiles.sourceIdentity, destination);
        requireResolvedLegacyIni(phpFiles.sourceIdentity);
      }
      if (destination) requireResolvedLegacyIni(destination + '\\php.exe');
      const running = action === 'uninstall' && phpFiles.manualRemoval !== 'unregister'
        ? runningPhpProcesses(phpFiles.sourceIdentity) : [];
      if (action === 'uninstall' && phpFiles.manualRemoval !== 'unregister') {
        const approved = phpFiles.processes;
        if (!approved || running.some(({ server, createdAt }) =>
          !approved.some((p) => p.pid === server.pid && p.createdAt === createdAt))) {
          throw new TauriRuntimeError({
            code: 'PLAN_STALE', message: '运行中的 PHP 进程已变更', retryable: true, next_actions: [],
          });
        }
      }
      const next = destination ? { ...runtime, id: installedId(version, runtime.ts), path: destination + '\\php.exe' } : null;
      const bound = phpSites.filter((site) => !site.bindingRemoved && site.runtimeId === id
        && phpSitePathKey(site.executablePath) === phpSitePathKey(phpFiles.sourceIdentity));
      if (bound.length) {
        const updatedAt = now();
        storeSites(phpSites.map((site) => bound.includes(site) ? (next
          ? { ...site, runtimeId: next.id, executablePath: next.path, version: next.version, updatedAt }
          : { ...site, bindingRemoved: true, updatedAt }) : site));
      }
      for (const { server } of running) stopPhpProcess(server.serverId);
      if (phpFiles.manualRemoval !== 'unregister') {
        const path = phpIniPath(phpFiles.sourceIdentity);
        const content = iniFiles.get(path);
        if (next && content !== undefined) iniFiles.set(phpIniPath(next.path), content);
        iniFiles.delete(path);
        const inventory = installedExtensions.get(phpFiles.sourceIdentity);
        if (next && inventory) installedExtensions.set(next.path, inventory);
        installedExtensions.delete(phpFiles.sourceIdentity);
      }
      if (phpCommands?.bindings) {
        snapshot.pathLease = {
          enabled: Object.keys(phpCommands.bindings).length > 0,
          runtimeId: phpCommands.defaultId,
          phpCommands: phpCommands.bindings,
        };
      }
      snapshot.runtimes = snapshot.runtimes.flatMap((candidate) => candidate.id === id ? (next ? [next] : []) : [candidate]);
      if (phpFiles.manualRemoval === 'unregister') {
        unregisteredPhp.set(id, { ...runtime, activation: 'disabled', availability: 'detected-unmanaged', source: 'detected-unmanaged' });
      } else if (phpFiles.manualRemoval === 'delete-directory') {
        unregisteredPhp.delete(id);
      }
      phpHistory.push(next ? { action, runtimeId: next.id, previousRuntimeId: id } : { action, runtimeId: id });
      snapshot.activities.unshift({
        id: planId,
        occurredAt: now(),
        title: '已' + (action === 'migrate' ? '迁移' : phpFiles.manualRemoval === 'unregister' ? '移除登记的' : '卸载') + ' PHP ' + version,
        detail: destination ?? phpFiles.installDirectory,
        tone: 'success',
      });
    },

    cancelPhpFiles(planId) {
      filePlans.delete(planId);
    },

    async retryPhpCleanup() {
      throw new Error('OPERATION_NOT_FOUND');
    },

    async planPhpUpgrade(runtimeId, artifactId, rollbackRuntimeId) {
      const source = snapshot.runtimes.find(({ id }) => id === runtimeId);
      if (!source) throw new Error('RUNTIME_NOT_FOUND');
      if (!managedPhpPath(source)) throw new Error('RUNTIME_NOT_MANAGED');
      if ((artifactId === null) === (rollbackRuntimeId === null)) throw new Error('INVALID_PHP_UPGRADE_TARGET');
      const build = phpBuildKey(source, source.ts);
      if (!build) throw new Error('PHP_BUILD_UNKNOWN');

      let target: RuntimeRecord;
      let targetExists = true;
      if (rollbackRuntimeId !== null) {
        const previous = snapshot.runtimes.find(({ id }) => id === rollbackRuntimeId);
        if (!previous || !managedPhpPath(previous) || previousPhpUpgradeRuntime(phpHistory, runtimeId) !== previous.id
          || phpBuildKey(previous, previous.ts) !== build) throw new Error('PHP_ROLLBACK_UNAVAILABLE');
        target = previous;
      } else {
        const artifact = initialPhpCatalog.find((candidate) => candidate.artifactId === artifactId);
        if (!artifact) throw new Error('CATALOG_ARTIFACT_NOT_FOUND');
        if (!artifact.available || artifact.officialOnly || artifact.lifecycle === 'revoked') throw new Error('CATALOG_ARTIFACT_UNAVAILABLE');
        if (!canUpgradeTo(source, artifact)) throw new Error('PHP_UPGRADE_INCOMPATIBLE');
        if (latestPhpUpgrade(source, initialPhpCatalog) !== artifact) throw new Error('PHP_UPGRADE_NOT_LATEST');
        const existing = snapshot.runtimes.find((candidate) => managedPhpPath(candidate) && matchesPhpArtifact(candidate, artifact));
        const path = managedDirectory(artifact.version) + '\\php.exe';
        if (!existing && snapshot.runtimes.some((candidate) => candidate.path?.toLowerCase() === path.toLowerCase())) throw new Error('VERSION_EXISTS');
        targetExists = existing !== undefined;
        target = existing ?? {
          ...source, id: installedId(artifact.version, source.ts), version: artifact.version,
          path, activation: 'disabled', eol: artifact.legacy, detail: '托管 PHP · 浏览器预览',
        };
      }
      if (target.activation === 'active') throw new Error('STATE_CHANGED');

      const pathLease = snapshot.pathLease;
      const previousDefaultId = pathLease.runtimeId;
      const [major, minor] = source.version.split('.');
      const command = `php${major}${minor}`;
      const defaultId = previousDefaultId === runtimeId ? target.id : previousDefaultId;
      const bindings = Object.fromEntries(Object.entries(pathLease.phpCommands ?? {})
        .map(([name, id]) => [name, id === runtimeId ? target.id : id]));
      if (source.activation === 'active') {
        bindings[command] = target.id;
        if (supportsBundledComposer(target.version)) bindings[command.replace('php', 'composer')] = target.id;
        else delete bindings[command.replace('php', 'composer')];
        if (defaultId === target.id) {
          bindings.php = target.id;
          if (supportsBundledComposer(target.version)) bindings.composer = target.id;
          else delete bindings.composer;
        }
      }
      const phpCommands = source.activation === 'active' ? {
        command, replacedRuntimeId: runtimeId, previousDefaultId, defaultId,
        bindings,
      } : undefined;
      const configRuntimeId = targetExists ? target.id : source.id;
      const config = await this.readPhpIni(configRuntimeId);
      if (config.path && config.legacy && config.sourceSha256 !== config.legacy.sha256) {
        throw new Error('请先处理 php.ini 配置冲突，再重试。');
      }
      const configPath = config.path ?? config.legacy?.path ?? null;
      const configContent = config.path ? config.content : config.legacy?.content;
      const extensions = getPhpIniExtensions(configContent ?? '', config.extensions, config.extensionDir,
        privateExtensionDlls(targetExists ? target.path! : source.path!)).filter(({ active }) => active > 0);
      const extensionInventory = installedExtensions.get(targetExists ? target.path! : source.path!);
      const external = extensions.filter(({ customPath, fileName }) => customPath || !fileName);
      const names = new Set([...Object.keys(extensionInventory ?? {}), ...external.map(({ name }) => name)]);
      const extensionMigrations: PhpExtensionMigration[] = [...names].sort().map((name) => {
        const enabled = extensions.some((extension) => extension.name === name);
        const version = extensionInventory?.[name];
        const blocked = external.some((extension) => extension.name === name);
        return {
          dllName: extensionFileName(name), artifactId: version ? previewExtensionId(name, version, build) : null, enabled,
          action: blocked ? 'block' : targetExists ? 'reuse-target' : 'migrate',
          reason: blocked ? '请先处理 php.ini 引用的外部或未知扩展。'
            : targetExists ? '沿用目标安装的扩展。' : name === 'imagick'
              ? '按匹配的模拟签名包重装：27 个核心 DLL 放在目标 php.exe 同目录，143 个文件（含主 DLL、格式模块及许可证）放在 ext\\menv-imagick；任何同名文件冲突均中止，保留启用状态和外部原件，用户级 PATH 保持不变。'
              : '按匹配的模拟清单安装扩展并保留启用状态。',
        };
      });
      const planId = 'upgrade-plan-' + crypto.randomUUID();
      const plan: PhpUpgradePlan = {
        planId,
        phpUpgrade: {
          artifactId, sourceVersion: source.version, targetVersion: target.version, targetExecutable: target.path!, targetExists,
          configSource: configPath, configIdentity: config.sourceSha256 ?? config.legacy?.sha256 ?? 'no-configuration',
          extensions: extensions.map(({ name }) => name),
          externalExtensions: external.map(({ name }) => name),
          ...(extensionMigrations.length ? { extensionMigrations } : {}),
        },
        ...(phpCommands ? { phpCommands } : {}),
      };
      upgradePlans.set(planId, { plan, source, target, pathLease, configPath: configPath ?? config.targetPath, configContent, extensionInventory });
      return structuredClone(plan);
    },

    async applyPhpUpgrade(planId) {
      const planned = upgradePlans.get(planId);
      if (!planned) throw new Error('PLAN_REQUIRED');
      const { plan: { phpUpgrade, phpCommands }, source, target, pathLease, configPath, configContent, extensionInventory } = planned;
      const currentTarget = snapshot.runtimes.find((runtime) => runtime.id === target.id || runtime.path === target.path);
      if (!snapshot.runtimes.includes(source) || snapshot.pathLease !== pathLease
        || currentTarget !== (phpUpgrade.targetExists ? target : undefined) || iniFiles.get(configPath) !== configContent
        || installedExtensions.get(phpUpgrade.targetExists ? target.path! : source.path!) !== extensionInventory) {
        throw new Error('STATE_CHANGED');
      }
      const blocked = phpUpgrade.extensionMigrations?.find(({ action }) => action === 'block');
      if (blocked) throw webError(blocked.reason, 'INVALID_PATH');

      const next = { ...target, activation: source.activation, operation: 'succeeded' } as const;
      if (!phpUpgrade.targetExists) {
        // shortcut: relocate literal preview ext paths, native handles full PHP ini path semantics.
        let content = (configContent ?? defaultIni).replace(/^[ \t]*(?:extension_dir|(?:zend_)?extension)[ \t]*=.*$/gim,
          (line) => line.replace(phpDirectory(source.path!) + '\\ext', phpDirectory(phpUpgrade.targetExecutable) + '\\ext'));
        const migrated = (phpUpgrade.extensionMigrations ?? []).filter(({ action }) => action === 'migrate');
        if (migrated.some(({ dllName }) => dllName === 'php_imagick.dll')) {
          const directory = phpDirectory(phpUpgrade.targetExecutable) + '\\ext';
          const dllPath = directory + '\\menv-imagick\\php_imagick.dll';
          const imagick = getPhpIniExtensions(content, [], directory, [dllPath]).find(({ name }) => name === 'imagick');
          if (imagick?.active && !imagick.customPath) {
            content = togglePhpIniExtension(togglePhpIniExtension(content, imagick, directory, false), imagick, directory, true);
          }
        }
        iniFiles.set(phpIniPath(phpUpgrade.targetExecutable), content);
        if (migrated.length && extensionInventory) {
          installedExtensions.set(phpUpgrade.targetExecutable, Object.fromEntries(Object.entries(extensionInventory)
            .filter(([name]) => migrated.some(({ dllName }) => dllName === extensionFileName(name)))));
        }
      }
      snapshot.runtimes = snapshot.runtimes
        .map((candidate) => candidate.id === source.id ? { ...source, activation: 'disabled' } : candidate.id === target.id ? next : candidate);
      if (!phpUpgrade.targetExists) snapshot.runtimes.push(next);
      if (phpCommands?.bindings) snapshot.pathLease = { enabled: true, runtimeId: phpCommands.defaultId, phpCommands: phpCommands.bindings };
      const action = phpUpgrade.artifactId === null ? 'rollback' : 'upgrade';
      phpHistory.push({ action, runtimeId: target.id, previousRuntimeId: source.id });
      snapshot.activities.unshift({
        id: planId, occurredAt: now(), title: `${action === 'upgrade' ? '升级' : '回退'} PHP ${target.version}`,
        detail: `${source.version} → ${target.version} · 浏览器预览`, tone: 'success',
      });
      upgradePlans.delete(planId);
    },

    cancelPhpUpgrade(planId) {
      upgradePlans.delete(planId);
    },

    async listPhpCatalog(refresh) {
      if (refresh) throw new Error('浏览器预览仅提供示例版本清单。');
      return structuredClone(initialPhpCatalog.map((artifact) => ({
        ...artifact,
        installed: artifact.installed || snapshot.runtimes.some((runtime) => managedPhpPath(runtime) && matchesPhpArtifact(runtime, artifact)),
      })));
    },

    async planPhpInstall(artifactId): Promise<RuntimeInstallPlan> {
      const artifact = initialPhpCatalog.find((candidate) => candidate.artifactId === artifactId);
      if (!artifact) throw new Error('CATALOG_ARTIFACT_NOT_FOUND');
      if (!artifact.available || artifact.lifecycle === 'revoked') throw new Error('CATALOG_ARTIFACT_UNAVAILABLE');
      const planId = `install-plan-${crypto.randomUUID()}`;
      const plan = { planId, artifact, installDirectory: managedDirectory(artifact.version) };
      installPlans.set(planId, plan);
      return structuredClone(plan);
    },

    async listPhpInstallPlans(): Promise<RuntimeInstallPlan[]> {
      return structuredClone([...installPlans.values()]);
    },

    async cancelPhpInstall(planId) {
      if (cancelledInstallPlans.has(planId)) return;
      if (completedInstallPlans.has(planId)) throw new Error('OPERATION_NOT_CANCELLABLE');
      if (!installPlans.has(planId)) throw new Error('PLAN_REQUIRED');
      installPlans.delete(planId);
      cancelledInstallPlans.add(planId);
    },

    async applyPhpInstall(planId) {
      if (cancelledInstallPlans.has(planId)) throw new Error('PLAN_CANCELLED');
      const plan = installPlans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const { artifact, installDirectory } = plan;
      installPlans.delete(planId);
      const runtimeId = installedId(artifact.version);
      if (!snapshot.runtimes.some((runtime) => runtime.id === runtimeId)) {
        iniFiles.set(installDirectory + '\\php.ini', defaultIni);
        phpHistory.push({ action: 'install', runtimeId });
        snapshot = {
          ...snapshot,
          runtimes: [
            ...snapshot.runtimes,
            {
              id: runtimeId,
              family: 'php',
              name: 'PHP',
              version: artifact.version,
              availability: 'managed',
              activation: 'disabled',
              health: 'healthy',
              operation: 'idle',
              architecture: 'x64',
              path: installDirectory + '\\php.exe',
              source: 'managed',
              lastCheckedAt: '刚刚',
              detail: `${artifact.threadSafety.toUpperCase()} · 已完成 SHA-256 校验`,
              ...(artifact.threadSafety === 'ts' || artifact.threadSafety === 'nts' ? { ts: artifact.threadSafety } : {}),
              eol: artifact.legacy,
            },
          ],
          activities: [
            {
              id: `activity-${Date.now()}`,
              occurredAt: '刚刚',
              title: `PHP ${artifact.version} 已下载`,
              detail: '已校验并登记为受管版本 · 默认未启用',
              tone: 'success',
            },
            ...snapshot.activities,
          ],
        };
      }
      completedInstallPlans.add(planId);
      return structuredClone(snapshot);
    },

    async planPhpRegister(path): Promise<RuntimeRegistrationPlan> {
      if (!path.trim()) throw new Error('INVALID_RUNTIME_PATH');
      path = path.replaceAll('/', '\\');
      const detected = [...snapshot.runtimes, ...unregisteredPhp.values()]
        .find(({ path: existing }) => existing?.toLowerCase() === path.toLowerCase());
      if (detected && detected.source !== 'detected-unmanaged') throw new Error('RUNTIME_ALREADY_REGISTERED');
      const planId = `register-plan-${crypto.randomUUID()}`;
      const version = path.match(/(?:^|\\)php-?(\d+\.\d+\.\d+)\\php\.exe$/i)?.[1];
      const ts = detected?.ts ?? (version ? /(?:^|[-\\/])ts(?:[\\/]|$)/i.test(path) ? 'ts' : 'nts' : undefined);
      const runtime: RuntimeRecord = {
        id: detected?.id ?? `php-manual-${crypto.randomUUID()}`,
        family: 'php',
        name: 'PHP',
        version: detected?.version ?? version ?? 'unknown',
        availability: 'manual',
        activation: detected?.activation ?? 'disabled',
        health: detected?.health ?? 'warning',
        operation: 'idle',
        architecture: detected?.architecture ?? (version ? 'x64' : 'unknown'),
        path: detected?.path ?? path,
        source: 'manual',
        lastCheckedAt: '刚刚',
        detail: '手动路径 · 等待确认登记',
        ...(ts ? { ts } : {}),
      };
      registerPlans.set(planId, runtime);
      return { planId, runtime: structuredClone(runtime) };
    },

    async applyPhpRegister(planId) {
      const runtime = registerPlans.get(planId);
      if (!runtime) throw new Error('PLAN_REQUIRED');
      registerPlans.delete(planId);
      const existing = snapshot.runtimes.find(({ id }) => id === runtime.id);
      if (!existing || existing.source === 'detected-unmanaged') {
        unregisteredPhp.delete(runtime.id);
        snapshot = {
          ...snapshot,
          runtimes: [...snapshot.runtimes.filter(({ id }) => id !== runtime.id), runtime],
          activities: [
            {
              id: `activity-${Date.now()}`,
              occurredAt: '刚刚',
              title: 'PHP 手动路径已登记',
              detail: '外部文件未复制、未覆盖、未启用',
              tone: 'success',
            },
            ...snapshot.activities,
          ],
        };
      }
      return structuredClone(snapshot);
    },

    cancelPhpRegister(planId) {
      registerPlans.delete(planId);
    },

    async planPhpIniBackup(runtimeId) {
      const runtime = snapshot.runtimes.find((candidate) => candidate.id === runtimeId);
      if (!runtime) throw new Error('RUNTIME_NOT_FOUND');
      const ini = await this.readPhpIni(runtimeId);
      const { path, sourceSha256 } = ini;
      if (!path || !sourceSha256) throw new Error('PHP_INI_NOT_FOUND');
      const planId = `ini-backup-plan-${crypto.randomUUID()}`;
      iniBackupPlans.set(planId, ini);
      return { planId, runtime: structuredClone(runtime), sourcePath: path, sourceSha256 };
    },

    async applyPhpIniBackup(planId) {
      const source = iniBackupPlans.get(planId);
      if (!source?.path) throw new Error('PLAN_REQUIRED');
      requireCurrentIni(source);
      iniBackupPlans.delete(planId);
      return {
        runtimeId: source.runtimeId,
        sourcePath: source.path,
        backupPath: recordBackup(planId, source.content),
      };
    },

    cancelPhpIniBackup(planId) {
      iniBackupPlans.delete(planId);
    },

    async planPhpIniSave(source, content, options) {
      const { runtime } = iniRuntime(source.runtimeId);
      if (!source.project && runtime.source !== 'managed' && !options?.externalConfirmed) throw new Error('PHP_INI_EXTERNAL_CONFIRMATION_REQUIRED');
      const current = await this.readPhpIni(source.runtimeId, source.project ?? undefined);
      if (current.sourceSha256 !== source.sourceSha256 || current.path !== source.path || current.targetPath !== source.targetPath) {
        throw new Error('PHP_INI_SOURCE_CHANGED');
      }
      const legacy = current.legacy;
      if (options?.legacy?.path !== legacy?.path || options?.legacy?.sha256 !== legacy?.sha256
        || (legacy && content !== legacy.content && (current.path === null || content !== current.content))) {
        throw new Error('PHP_INI_LEGACY_CHOICE_REQUIRED');
      }
      const template = source.template && source.template.content === content ? source.template : null;
      if (template && (current.template?.path !== template.path || current.template.sha256 !== template.sha256 || current.template.content !== content)) {
        throw new Error('PHP_INI_SOURCE_CHANGED');
      }
      if (source.project && !current.path && !template) {
        throw new Error(current.template ? '创建项目独立配置时须复制 PHP 版本配置原文。' : '请先创建 PHP 版本的 php.ini。');
      }
      const planId = `ini-save-plan-${crypto.randomUUID()}`;
      iniSavePlans.set(planId, { source: { ...current, template }, content });
      return { planId, targetPath: current.targetPath };
    },

    async applyPhpIniSave(planId) {
      const plan = iniSavePlans.get(planId);
      if (!plan) throw new Error('PLAN_REQUIRED');
      const { source, content } = plan;
      const { runtimeId, targetPath: path, legacy, project } = source;
      const executable = requireCurrentIni(source);
      const pending = project ? null : pendingLegacyIni(executable);
      if (pending?.path !== legacy?.path || pending?.content !== legacy?.content) throw new Error('PHP_INI_SOURCE_CHANGED');
      const keepLocal = legacy && source.path && source.content === content;
      const backupPath = source.path && !keepLocal ? recordBackup(planId, source.content) : null;
      if (project) projectIniFiles.set(phpSitePathKey(path), content);
      else if (!keepLocal) iniFiles.set(path, content);
      if (legacy) {
        iniFiles.set(legacy.path + '.' + planId + '.bak', legacy.content);
        iniFiles.delete(legacy.path);
      }
      iniSavePlans.delete(planId);
      snapshot.activities.unshift({
        id: planId,
        occurredAt: now(),
        title: `保存 php.ini · ${runtimeId}`,
        detail: project ? '已保存项目独立配置' : legacy ? '已处理旧配置并保留原文件' : '已保存同目录配置',
        tone: 'success',
      });
      return {
        runtimeId,
        path,
        backupPath,
        operationId: planId,
      };
    },

    cancelPhpIniSave(planId) {
      iniSavePlans.delete(planId);
    },

    async readPhpIni(runtimeId, project) {
      const { executable, runtime, targetPath: versionPath } = iniRuntime(runtimeId);
      const targetPath = project ? projectIniTarget(project) : versionPath;
      const stored = project ? projectIniFiles.get(phpSitePathKey(targetPath)) : iniFiles.get(targetPath);
      const legacy = project ? null : pendingLegacyIni(executable);
      const template = stored === undefined && !legacy ? previewIniTemplate(executable, runtime, !!project) : null;
      return {
        runtimeId,
        path: stored === undefined ? null : targetPath,
        content: stored ?? '',
        truncated: false,
        sourceSha256: stored === undefined ? null : await iniSha256(stored),
        targetPath,
        extensionDir: phpDirectory(versionPath) + '\\ext',
        extensions: extensionFiles(executable),
        ...(project ? { project: { ...project } } : { legacy: legacy && { ...legacy, sha256: await iniSha256(legacy.content) } }),
        template: template && { ...template, sha256: await iniSha256(template.content) },
      };
    },

    async listPhpExtensions(runtimeId, checkLoaded, project) {
      const { runtime, executable } = iniRuntime(runtimeId);
      const path = project ? projectIniTarget(project) : null;
      const projectContent = path && projectIniFiles.get(phpSitePathKey(path));
      const config = path
        ? typeof projectContent === 'string' ? { path, content: projectContent } : null
        : effectiveVersionIni(executable, runtime.source === 'managed');
      if (checkLoaded && !config) throw webError('当前配置还未创建，请先保存 php.ini 再检查加载状态。', 'INVALID_PATH');
      const checked = checkLoaded && config ? extensionModules(runtime, executable, config.content) : null;
      return {
        builtIn: builtInExtensions(runtime), bundled: [...bundledExtensions],
        loaded: checked?.loaded ?? null, iniPath: config ? config.path : null,
        hadStartupDiagnostics: checked?.hadStartupDiagnostics ?? false,
        options: extensionOptions(runtime, executable),
        warnings: [],
      };
    },

    async planPhpExtension(runtimeId, action, artifactId, externalConfirmed) {
      const plan = { planId: crypto.randomUUID(), phpExtension: bindExtension(runtimeId, action, artifactId, externalConfirmed) };
      extensionPlans.set(plan.planId, { plan, runtimeId });
      return structuredClone(plan);
    },

    async applyPhpExtension(planId) {
      const pending = extensionPlans.get(planId);
      if (!pending) throw new Error('PLAN_REQUIRED');
      const { runtimeId, plan: { phpExtension } } = pending;
      const { action, artifactId, manual, name, version } = phpExtension;
      const current = bindExtension(runtimeId, action, artifactId, manual);
      if (current.dllPath !== phpExtension.dllPath || current.sourceIdentity !== phpExtension.sourceIdentity || current.manual !== manual) {
        throw webError('PHP 扩展计划已变更，请重新生成计划。', 'STATE_CHANGED');
      }
      const { executable } = iniRuntime(runtimeId);
      const inventory = { ...installedExtensions.get(executable) };
      if (action === 'uninstall') delete inventory[name];
      else inventory[name] = version;
      installedExtensions.set(executable, inventory);
      extensionPlans.delete(planId);
    },

    async openPhpIniDirectory(runtimeId) {
      iniRuntime(runtimeId);
      throw new Error('浏览器预览无法打开本机 PHP 目录。');
    },

    async choosePhpDocroot() {
      return 'C:\\Projects\\demo\\public';
    },

    async choosePhpSiteIni() {
      return exampleSiteIni;
    },

    async inspectPhpSiteProject(input) {
      return inspectPhpSiteProject(input);
    },

    async checkPhpSiteExtensions(input) {
      const site = inspectPhpSiteProject(input);
      const iniPath = input.iniMode === 'version' ? site.versionIniPath : input.iniPath;
      const { runtime, executable } = input.runtimeId ? iniRuntime(input.runtimeId) : { runtime: null, executable: null };
      const content = iniPath && (projectIniFiles.get(phpSitePathKey(iniPath)) ?? iniFiles.get(iniPath));
      const checked = runtime && executable && !site.iniProblem ? extensionModules(runtime, executable, content || '') : null;
      const warnings = site.iniProblem ? [site.iniProblem] : [];
      if (checked?.hadStartupDiagnostics) warnings.push('模拟 PHP 启动检测发现扩展配置问题。');
      // shortcut: preview Laravel fixtures use fixed Composer requirements, native inspection reads project metadata.
      const rows = site.framework === 'laravel' ? [
        ...['ctype', 'curl', 'dom', 'fileinfo', 'filter', 'hash', 'mbstring', 'openssl', 'pcre', 'pdo', 'session', 'tokenizer', 'xml']
          .map((extension) => ({ extension, constraint: '*', source: 'Laravel 12/13 官方基础要求', devOnly: false })),
        { extension: 'filter', constraint: '*', source: 'composer.json require', devOnly: false },
        { extension: 'redis', constraint: '>=6.2', source: 'composer.lock example/cache', devOnly: false },
        { extension: 'xdebug', constraint: '*', source: 'composer.json require-dev', devOnly: true },
      ] : [];
      const requirements = rows.map((row): PhpSiteExtensionRequirement => {
        const installedVersion = checked?.loaded[row.extension] ?? null;
        const status = !checked ? 'needsReview' : !installedVersion ? 'missing'
          : row.constraint !== '*' && comparePhpVersions(installedVersion, row.constraint.slice(2)) < 0 ? 'versionMismatch' : 'satisfied';
        return { ...row, installedVersion, status };
      });
      return { iniPath, requirements, warnings };
    },

    async listPhpSites() {
      return structuredClone(phpSites.map((site) => {
        const problem = siteBindingProblem(site);
        if (problem) return { ...site, problem };
        const launchProblem = (diagnostic: boolean) => {
          try {
            validatedSiteInput({ ...site, host: '127.0.0.1' }, site.id, true, diagnostic);
            return null;
          } catch (error) {
            if (!(error instanceof TauriRuntimeError)) throw error;
            return error.message;
          }
        };
        const issue = launchProblem(false);
        const canDiagnose = siteCanDiagnose(site) && (!issue || !launchProblem(true));
        return { ...site, ...(issue ? { problem: issue } : {}), ...(canDiagnose ? { canDiagnose } : {}) };
      }));
    },

    async planPhpSite(draft, siteId) {
      if (draft && draft.id !== siteId) throw new Error('INVALID_SITE_REQUEST');
      const previous = siteId === null ? undefined : getSite(siteId);
      let site = previous;
      if (draft) {
        const details = validatedSiteInput({ ...draft, host: '127.0.0.1' }, siteId);
        const updatedAt = now();
        site = {
          ...details, id: siteId ?? crypto.randomUUID(),
          createdAt: previous?.createdAt ?? updatedAt, updatedAt, bindingRemoved: false,
        };
        checkSiteSave(site, previous, draft.allowDuplicate);
      }
      if (!site) throw new Error('INVALID_SITE_REQUEST');
      const plan = { planId: `site-plan-${crypto.randomUUID()}`, site, serverId: runningSite(site.id)?.serverId ?? null };
      sitePlans.set(plan.planId, { plan, previous, remove: !draft, allowDuplicate: draft?.allowDuplicate ?? false });
      return structuredClone(plan);
    },

    async applyPhpSite(planId) {
      const pending = sitePlans.get(planId);
      if (!pending) throw new Error('PLAN_REQUIRED');
      const { plan: { site, serverId }, previous, remove, allowDuplicate } = pending;
      if (phpSites.find(({ id }) => id === site.id) !== previous || (runningSite(site.id)?.serverId ?? null) !== serverId) {
        throw webError('网站配置或运行实例已变更，请重新确认。', 'PLAN_STALE', true);
      }
      if (!remove) {
        validatedSiteInput({ ...site, host: '127.0.0.1' }, site.id);
        checkSiteSave(site, previous, allowDuplicate);
      }
      storeSites(previous
        ? phpSites.flatMap((candidate) => candidate.id === site.id ? (remove ? [] : [site]) : [candidate])
        : [...phpSites, site]);
      if (remove && serverId) stopPhpProcess(serverId);
      sitePlans.delete(planId);
      snapshot.activities.unshift({
        id: planId, occurredAt: now(), title: `${remove ? '移除' : '保存'}网站 ${site.name}`,
        detail: '浏览器预览', tone: 'success',
      });
    },

    cancelPhpSite(planId) {
      sitePlans.delete(planId);
    },

    async startSavedPhpSite(siteId) {
      const site = getSite(siteId);
      const problem = siteBindingProblem(site);
      if (problem) throw webError(problem, 'PHP_SITE_BINDING_UNAVAILABLE');
      return startPhpServer({ ...site, host: '127.0.0.1' }, siteId);
    },

    async diagnosePhpSite(siteId, expectedServerId) {
      const site = getSite(siteId);
      const problem = siteBindingProblem(site);
      if (problem) throw webError(problem, 'PHP_SITE_BINDING_UNAVAILABLE');
      if (!siteCanDiagnose(site)) throw webError('该网站已使用最小配置。', 'INVALID_PATH');
      return startPhpServer({ ...site, host: '127.0.0.1' }, siteId, expectedServerId);
    },

    async openPhpSiteDirectory(siteId) {
      getSite(siteId);
    },

    async startPhpServer(input) {
      return startPhpServer(input);
    },

    async stopPhpServer(serverId) {
      stopPhpProcess(serverId);
    },

    async getCurrentPhpServer() {
      return structuredClone(phpProcesses.values().next().value?.server ?? null);
    },

    async listPhpServers() {
      return structuredClone([...phpProcesses.values()].map(({ server }) => server));
    },

    async suggestPhpServerPort(excludeSiteId) {
      const occupied = occupiedPorts(excludeSiteId ?? null);
      const active = excludeSiteId ? runningSite(excludeSiteId) : undefined;
      if (active) occupied.add(active.port);
      for (let port = 8000; port <= 65535; port++) {
        if (!occupied.has(port) && !isBlockedWebPort(port)) return port;
      }
      throw webError('找不到可用的本地 PHP 服务端口。');
    },

    async getPhpServerStatus(serverId) {
      return phpProcesses.has(serverId);
    },

    async openPhpServer(serverId) {
      if (!phpProcesses.has(serverId)) {
        throw webError('模拟 PHP 服务已停止。', 'PHP_SERVER_NOT_RUNNING');
      }
      phpServerLogs.set(serverId, `${phpServerLogs.get(serverId)}\n模拟打开地址`);
    },

    async readPhpServerLog(serverId) {
      const content = phpServerLogs.get(serverId);
      if (content === undefined) throw new Error('PHP_SERVER_LOG_NOT_FOUND');
      return content;
    },

    async diagnoseWebServers() {
      const iisConfig = 'C:\\Windows\\System32\\inetsrv\\config\\applicationHost.config';
      const nginxConfig = 'C:\\nginx\\conf\\nginx.conf';
      return [
        {
          server: 'IIS', detected: true, checkedPaths: [iisConfig], configPaths: [iisConfig],
          phpReferences: ['FastCGI 引用 · php-cgi.exe（模拟）'], readErrors: [], warnings: [],
        },
        {
          server: 'Apache', detected: false, checkedPaths: ['C:\\Apache24\\conf\\httpd.conf'], configPaths: [],
          phpReferences: [], readErrors: [], warnings: [],
        },
        {
          server: 'Nginx', detected: false, checkedPaths: [nginxConfig], configPaths: [], phpReferences: [],
          readErrors: [`${nginxConfig}：模拟访问被拒绝`], warnings: [],
        },
      ];
    },
  };
}
