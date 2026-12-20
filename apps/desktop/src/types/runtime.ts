export type RuntimeFamily = 'php' | 'node' | 'mysql' | 'python';

export type RuntimeAvailability =
  | 'not-installed'
  | 'detected-unmanaged'
  | 'manual'
  | 'managed'
  | 'invalid-path'
  | 'unsupported';

export type ActivationState = 'disabled' | 'enabling' | 'active' | 'disabling' | 'failed';
export type HealthState = 'unknown' | 'healthy' | 'warning' | 'error';
export type OperationState = 'idle' | 'queued' | 'running' | 'succeeded' | 'failed' | 'cancelled';

export interface RuntimeRecord {
  id: string;
  family: RuntimeFamily;
  name: string;
  version: string;
  availability: RuntimeAvailability;
  activation: ActivationState;
  health: HealthState;
  operation: OperationState;
  architecture: 'x64' | 'x86' | 'arm64' | 'unknown';
  path: string | null;
  source: 'managed' | 'manual' | 'detected-unmanaged';
  lastCheckedAt: string;
  detail: string;
  eol?: boolean;
  ts?: 'ts' | 'nts';
}

export interface ActivityEntry {
  id: string;
  occurredAt: string;
  title: string;
  detail: string;
  tone: 'neutral' | 'success' | 'warning' | 'error';
}

export interface PhpHistoryEntry {
  action: 'upgrade' | 'rollback' | 'migrate' | 'uninstall' | 'install';
  runtimeId: string;
  previousRuntimeId?: string;
}

export interface EnvironmentSnapshot {
  platform: 'windows';
  platformLabel: string;
  pathLease: { enabled: boolean; runtimeId: string | null; phpCommands?: Record<string, string> };
  runtimes: RuntimeRecord[];
  activities: ActivityEntry[];
  lastScanAt: string | null;
  pendingPhpCleanup?: PendingPhpCleanup[];
  phpHistory?: PhpHistoryEntry[];
}

/**
 * A catalog entry is metadata only until the user confirms an install plan.
 * Keeping this separate from RuntimeRecord prevents a downloadable artifact
 * from being shown as installed or enabled before the native service reports
 * it in the environment snapshot.
 */
export interface RuntimeCatalogArtifact {
  artifactId: string;
  family: RuntimeFamily;
  version: string;
  architecture: 'x64' | 'x86' | 'arm64' | 'unknown';
  threadSafety: 'ts' | 'nts' | 'not-applicable' | 'unknown';
  lifecycle: 'supported' | 'eol' | 'archival' | 'revoked' | 'unknown';
  legacy: boolean;
  archival: boolean;
  available: boolean;
  installed: boolean;
  officialOnly?: boolean;
  fileName?: string;
  sizeBytes?: number;
}

export interface RuntimeInstallPlan {
  planId: string;
  artifact: RuntimeCatalogArtifact;
  installDirectory: string;
}

export interface RuntimeRegistrationPlan {
  planId: string;
  runtime: RuntimeRecord;
}

export type PhpChangeAction = 'enable' | 'disable' | 'set-default';
export type PhpFileAction = 'migrate' | 'uninstall';
export type PhpManualRemoval = 'unregister' | 'delete-directory';

export interface PhpFileProcess {
  pid: number;
  executable: string;
  createdAt: string;
}

export interface PhpFileChange {
  installDirectory: string;
  destinationDirectory: string | null;
  iniPath: string | null;
  backupPaths: string[];
  journalPath: string | null;
  sourceIdentity: string;
  processes?: PhpFileProcess[];
  manualRemoval?: PhpManualRemoval;
}

export interface PhpFilePlan {
  planId: string;
  phpFiles: PhpFileChange;
  phpCommands?: PhpCommandChange;
}

export interface PhpUpgradeBinding {
  artifactId: string | null;
  sourceVersion: string;
  targetVersion: string;
  targetExecutable: string;
  targetExists: boolean;
  configSource: string | null;
  configIdentity: string;
  extensions: string[];
  externalExtensions: string[];
  extensionMigrations?: PhpExtensionMigration[];
}

export interface PhpExtensionMigration {
  dllName: string;
  artifactId: string | null;
  enabled: boolean;
  action: 'migrate' | 'keep-source' | 'reuse-target' | 'block';
  reason: string;
}

export interface PhpUpgradePlan {
  planId: string;
  phpUpgrade: PhpUpgradeBinding;
  phpCommands?: PhpCommandChange;
}

export interface PendingPhpCleanup {
  operationId: string;
  installDirectory: string;
  destinationDirectory: string | null;
  manualRemoval?: PhpManualRemoval;
}

export interface PhpCommandChange {
  command: string;
  replacedRuntimeId?: string | null;
  previousDefaultId: string | null;
  defaultId: string | null;
  bindings?: Record<string, string>;
}

export interface PhpIniProject {
  projectRoot: string;
  runDirectory: string;
}

export type PhpExtensionAction = 'install' | 'upgrade' | 'uninstall';

export interface PhpExtensionOption {
  name: string;
  fileName: string;
  installed: string | null;
  installedArtifactId: string | null;
  available: string | null;
  artifactId: string | null;
  canUpgrade: boolean;
  reason: string | null;
}

export interface PhpExtensionReport {
  builtIn: Record<string, string>;
  bundled: string[];
  loaded: Record<string, string> | null;
  iniPath: string | null;
  hadStartupDiagnostics: boolean;
  options: PhpExtensionOption[];
  warnings: string[];
}

export interface PhpExtensionBinding {
  action: PhpExtensionAction;
  artifactId: string;
  name: string;
  version: string;
  previousVersion: string | null;
  dllPath: string;
  phpBuild: string;
  sourceIdentity: string;
  sha256: string;
  size: number;
  manual: boolean;
  runtimeFileCount?: number;
  rootFileCount?: number;
  bundleSha256?: string;
}

export interface PhpExtensionPlan {
  planId: string;
  phpExtension: PhpExtensionBinding;
}

export interface PhpIniResult {
  runtimeId: string;
  path: string | null;
  content: string;
  truncated: false;
  sourceSha256: string | null;
  targetPath: string;
  extensionDir: string;
  extensions: string[];
  legacy?: { path: string; content: string; sha256: string } | null;
  project?: PhpIniProject | null;
  template?: { path: string; content: string; sha256: string } | null;
}

export interface PhpIniSaveOptions {
  externalConfirmed: boolean;
  legacy: { path: string; sha256: string } | null;
}

export interface PhpIniSavePlan {
  planId: string;
  targetPath: string;
}

export interface PhpIniSaveResult {
  runtimeId: string;
  path: string;
  backupPath: string | null;
  operationId: string;
}

export interface PhpIniBackupInfo {
  runtimeId: string;
  sourcePath: string;
  backupPath: string;
}

export type PhpSiteServerMode = 'auto' | 'php' | 'laravel';
export type PhpSiteIniMode = 'version' | 'minimal' | 'custom';

export interface PhpSiteProject {
  projectRoot: string;
  runDirectory: string;
  framework: string;
  serverMode: PhpSiteServerMode;
  iniMode: PhpSiteIniMode;
  iniPath: string | null;
}

export interface PhpSiteInspectionInput {
  projectRoot: string;
  runDirectory: string | null;
  runtimeId: string | null;
  port: number | null;
  excludeSiteId: string | null;
  iniMode: PhpSiteIniMode;
  iniPath: string | null;
  serverMode: PhpSiteServerMode;
}

export interface PhpSiteInspection {
  projectRoot: string;
  framework: string;
  runDirectory: string;
  directories: string[];
  docroot: string;
  entry: string | null;
  phpRequirement: string | null;
  phpCompatible: boolean | null;
  composerReady: boolean | null;
  laravelRouter: string | null;
  warnings: string[];
  blockers: string[];
  versionIniPath: string | null;
  versionIniExists: boolean;
  portProblem: string | null;
  iniProblem: string | null;
  canCreateProjectIni?: boolean;
}

export type PhpSiteExtensionStatus = 'satisfied' | 'missing' | 'versionMismatch' | 'needsReview';

export interface PhpSiteExtensionRequirement {
  extension: string;
  constraint: string;
  source: string;
  devOnly: boolean;
  installedVersion: string | null;
  status: PhpSiteExtensionStatus;
}

export interface PhpSiteExtensionReport {
  iniPath: string | null;
  requirements: PhpSiteExtensionRequirement[];
  warnings: string[];
}

export interface PhpSite {
  id: string;
  runtimeId: string;
  executablePath: string;
  version: string;
  name: string;
  docroot: string;
  port: number;
  createdAt: string;
  updatedAt: string;
  bindingRemoved: boolean;
  problem?: string | null;
  canDiagnose?: boolean;
  project?: PhpSiteProject | null;
}

export interface PhpSiteDraft {
  id: string | null;
  runtimeId: string;
  name: string;
  docroot: string;
  port: number;
  allowDuplicate: boolean;
  project?: PhpSiteProject | null;
}

export interface PhpSitePlan {
  planId: string;
  site: PhpSite;
  serverId: string | null;
}

export interface PhpServerInfo {
  serverId: string;
  siteId?: string | null;
  runtimeId: string;
  version: string;
  name: string;
  executablePath: string;
  docroot: string;
  endpoint: string;
  port: number;
  pid: number;
  logPath: string;
  project?: PhpSiteProject | null;
  diagnostic?: boolean;
}

export interface WebServerDiagnostic {
  server: string;
  detected: boolean;
  checkedPaths: string[];
  configPaths: string[];
  phpReferences: string[];
  readErrors: string[];
  warnings: string[];
}

export interface RuntimeService {
  getSnapshot(): Promise<EnvironmentSnapshot>;
  scan(): Promise<EnvironmentSnapshot>;
  planPhpChange(action: PhpChangeAction, runtimeId: string): Promise<{ planId: string; phpCommands: PhpCommandChange }>;
  applyPhpChange(planId: string): Promise<void>;
  cancelPhpChange(planId: string): void;
  planPhpFiles(action: PhpFileAction, runtimeId: string, manualRemoval?: PhpManualRemoval): Promise<PhpFilePlan>;
  applyPhpFiles(planId: string): Promise<void>;
  cancelPhpFiles(planId: string): void;
  retryPhpCleanup(operationId: string): Promise<void>;
  planPhpUpgrade(runtimeId: string, artifactId: string | null, rollbackRuntimeId: string | null): Promise<PhpUpgradePlan>;
  applyPhpUpgrade(planId: string): Promise<void>;
  cancelPhpUpgrade(planId: string): void;
  /** Read verified catalog metadata; this never downloads or mutates files. */
  listPhpCatalog(refresh?: boolean): Promise<RuntimeCatalogArtifact[]>;
  /** Create an install plan. Applying it still requires explicit UI confirmation. */
  planPhpInstall(artifactId: string): Promise<RuntimeInstallPlan>;
  /** Recover unexpired plans persisted before a desktop restart. */
  listPhpInstallPlans(): Promise<RuntimeInstallPlan[]>;
  /** Apply a previously confirmed install plan and return the refreshed state. */
  applyPhpInstall(planId: string): Promise<EnvironmentSnapshot>;
  /** Cancel a persisted install plan before installation starts. */
  cancelPhpInstall(planId: string): Promise<void>;
  /** Verify and manually register an external PHP path after confirmation. */
  planPhpRegister(path: string): Promise<RuntimeRegistrationPlan>;
  applyPhpRegister(planId: string): Promise<EnvironmentSnapshot>;
  cancelPhpRegister(planId: string): void;
  planPhpIniBackup(runtimeId: string): Promise<{ planId: string; runtime: RuntimeRecord; sourcePath: string; sourceSha256: string }>;
  applyPhpIniBackup(planId: string): Promise<PhpIniBackupInfo>;
  cancelPhpIniBackup(planId: string): void;
  planPhpIniSave(source: PhpIniResult, content: string, options?: PhpIniSaveOptions): Promise<PhpIniSavePlan>;
  applyPhpIniSave(planId: string): Promise<PhpIniSaveResult>;
  cancelPhpIniSave(planId: string): void;
  readPhpIni(runtimeId: string, project?: PhpIniProject): Promise<PhpIniResult>;
  listPhpExtensions(runtimeId: string, checkLoaded: boolean, project?: PhpIniProject | null): Promise<PhpExtensionReport>;
  planPhpExtension(runtimeId: string, action: PhpExtensionAction, artifactId: string, externalConfirmed: boolean): Promise<PhpExtensionPlan>;
  applyPhpExtension(planId: string): Promise<void>;
  openPhpIniDirectory(runtimeId: string): Promise<void>;
  choosePhpDocroot(): Promise<string | null>;
  choosePhpSiteIni(): Promise<string | null>;
  inspectPhpSiteProject(input: PhpSiteInspectionInput): Promise<PhpSiteInspection>;
  checkPhpSiteExtensions(input: PhpSiteInspectionInput): Promise<PhpSiteExtensionReport>;
  listPhpSites(): Promise<PhpSite[]>;
  planPhpSite(draft: PhpSiteDraft | null, siteId: string | null): Promise<PhpSitePlan>;
  applyPhpSite(planId: string): Promise<void>;
  cancelPhpSite(planId: string): void;
  startSavedPhpSite(siteId: string): Promise<PhpServerInfo>;
  diagnosePhpSite(siteId: string, expectedServerId: string | null): Promise<PhpServerInfo>;
  openPhpSiteDirectory(siteId: string): Promise<void>;
  startPhpServer(input: {
    runtimeId: string; docroot: string; host: string; port: number; name?: string; allowDuplicate?: boolean;
  }): Promise<PhpServerInfo>;
  stopPhpServer(serverId: string): Promise<void>;
  getCurrentPhpServer(): Promise<PhpServerInfo | null>;
  listPhpServers(): Promise<PhpServerInfo[]>;
  suggestPhpServerPort(excludeSiteId?: string): Promise<number>;
  getPhpServerStatus(serverId: string): Promise<boolean>;
  openPhpServer(serverId: string): Promise<void>;
  readPhpServerLog(serverId: string): Promise<string>;
  diagnoseWebServers(): Promise<WebServerDiagnostic[]>;
}

export const familyLabels: Record<RuntimeFamily, string> = {
  php: 'PHP',
  node: 'Node.js',
  mysql: 'MySQL',
  python: 'Python',
};

export const availabilityLabels: Record<RuntimeAvailability, string> = {
  'not-installed': '未安装',
  'detected-unmanaged': '已检测 · 未托管',
  manual: '手动登记',
  managed: '已托管',
  'invalid-path': '路径无效',
  unsupported: '不支持',
};

export const activationLabels: Record<ActivationState, string> = {
  disabled: '未启用',
  enabling: '启用中',
  active: '已启用',
  disabling: '停用中',
  failed: '启用失败',
};

export const healthLabels: Record<HealthState, string> = {
  unknown: '未检查',
  healthy: '健康',
  warning: '需检查',
  error: '异常',
};

export function managedPhpPath(runtime: RuntimeRecord): string | null {
  if (runtime.family !== 'php' || runtime.availability !== 'managed' || runtime.source !== 'managed') return null;
  return runtime.path;
}

export function manualPhpPath(runtime: RuntimeRecord): string | null {
  if (runtime.family !== 'php' || runtime.availability !== 'manual' || runtime.source !== 'manual') return null;
  return runtime.path;
}

export function isLegacyManagedPhpPath(path: string): boolean {
  return /\\cxszn-menv\\versions\\php\\\d+\.\d+\.\d+\\x86_64\\php\.exe$/i.test(path);
}
