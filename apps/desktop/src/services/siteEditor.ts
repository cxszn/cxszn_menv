import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue';
import type {
  PhpSite, PhpSiteExtensionReport, PhpSiteExtensionRequirement, PhpSiteExtensionStatus,
  PhpSiteIniMode, PhpSiteInspection, PhpSiteInspectionInput, PhpSiteServerMode, RuntimeService,
} from '../types/runtime';
import { phpSitePathKey } from './phpSiteFields';

type SiteIniMode = Exclude<PhpSiteIniMode, 'minimal'>;
const projectIniRelativePath = '\\.cxszn_menv\\php.ini';

export function useSiteProjectEditor(
  seed: Pick<PhpSite, 'docroot' | 'project'> | null,
  context: () => Pick<PhpSiteInspectionInput, 'runtimeId' | 'port' | 'excludeSiteId'>,
  inspect: RuntimeService['inspectPhpSiteProject'],
  describeError: (cause: unknown, fallback: string) => string,
  editing = Boolean(seed),
) {
  const projectRoot = ref(seed?.project?.projectRoot ?? seed?.docroot ?? '');
  const runDirectory = ref(seed?.project?.runDirectory ?? (seed ? '.' : null));
  const serverMode = ref<PhpSiteServerMode>(seed?.project?.serverMode ?? (seed ? 'php' : 'auto'));
  const savedIniMode = seed?.project?.iniMode;
  const editIniMode = savedIniMode === 'minimal' ? '' : savedIniMode ?? '';
  const iniMode = ref<SiteIniMode | ''>(editing ? editIniMode : 'version');
  const selectedIniPath = ref(seed?.project?.iniPath ?? null);
  const report = shallowRef<PhpSiteInspection | null>(null);
  const directories = ref<string[]>([]);
  const detectedDirectory = ref('');
  const suggestedIniPath = computed(() => {
    const root = projectRoot.value.trim().replaceAll('/', '\\').replace(/\\+$/, '');
    const run = (runDirectory.value ?? detectedDirectory.value).trim();
    if (!/^[a-z]:\\.+/i.test(root) || !run || run === '.' || run.split(/[\\/]/).includes('..')) return '';
    return root + projectIniRelativePath;
  });
  const iniPath = computed({
    get: () => selectedIniPath.value ?? (iniMode.value === 'custom' ? suggestedIniPath.value : ''),
    set: (path: string) => { selectedIniPath.value = path; },
  });

  function useSuggestedIni() {
    selectedIniPath.value = null;
  }

  const inspectPending = ref(false);
  const inspectError = ref('');
  const projectIniSelected = computed(() => {
    if (!suggestedIniPath.value || report.value?.runDirectory === '.') return false;
    const target = report.value ? report.value.projectRoot + projectIniRelativePath : suggestedIniPath.value;
    return phpSitePathKey(iniPath.value) === phpSitePathKey(target);
  });
  const projectIniAction = computed(() => {
    if (iniMode.value !== 'custom' || !projectIniSelected.value || !report.value) return null;
    if (!report.value.iniProblem) return 'edit';
    return report.value.canCreateProjectIni ? 'create' : null;
  });
  const saveBlocked = computed(() => !iniMode.value || !report.value || Boolean(report.value.iniProblem || report.value.portProblem));
  const startBlocked = computed(() => saveBlocked.value || Boolean(report.value?.blockers.length));
  const input = computed<PhpSiteInspectionInput>(() => ({
    ...context(),
    projectRoot: projectRoot.value.trim(),
    runDirectory: runDirectory.value?.trim().replaceAll('\\', '/') ?? null,
    serverMode: serverMode.value,
    iniMode: iniMode.value || 'minimal',
    iniPath: iniMode.value === 'custom' ? iniPath.value.trim() || null : null,
  }));
  let sequence = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function invalidate() {
    clearTimeout(timer);
    const request = ++sequence;
    report.value = null;
    inspectError.value = '';
    inspectPending.value = Boolean(input.value.projectRoot);
    return request;
  }

  async function check(values: PhpSiteInspectionInput, request: number) {
    if (!values.projectRoot) return;
    const directory = values.runDirectory;
    if (directory !== null && (!directory || directory.startsWith('/') || directory.includes(':') || directory.split('/').includes('..'))) {
      inspectPending.value = false;
      inspectError.value = '运行目录必须是项目内的相对路径，例如 . 或 public。';
      return;
    }
    timer = setTimeout(() => {
      sequence++;
      inspectPending.value = false;
      inspectError.value = '项目识别超时，请重试。';
    }, 3000);
    try {
      const result = await inspect(values);
      if (request !== sequence) return;
      directories.value = result.directories;
      if (directory === null) detectedDirectory.value = result.runDirectory;
      // Learning the web root may have scheduled validation of a newly suggested ini.
      if (request !== sequence) return;
      report.value = result;
    } catch (cause) {
      if (request === sequence) inspectError.value = describeError(cause, '无法识别项目');
    } finally {
      if (request === sequence) {
        clearTimeout(timer);
        inspectPending.value = false;
      }
    }
  }

  function refresh() {
    return check(input.value, invalidate());
  }

  watch(input, (values, previous) => {
    const request = invalidate();
    if (values.projectRoot !== previous.projectRoot) {
      directories.value = [];
      detectedDirectory.value = '';
      if (request !== sequence) return;
    }
    if (values.projectRoot) timer = setTimeout(() => { void check(values, request); }, 300);
  }, { flush: 'sync' });

  onScopeDispose(() => { clearTimeout(timer); sequence++; });

  return {
    projectRoot, runDirectory, serverMode, iniMode, iniPath, suggestedIniPath, useSuggestedIni, projectIniSelected, projectIniAction,
    report, directories, detectedDirectory,
    inspectPending, inspectError, saveBlocked, startBlocked, input, refresh,
  };
}

type ExtensionCheckState =
  | { phase: 'idle' | 'pending' | 'stale' | 'cancelled' }
  | { phase: 'ready'; report: PhpSiteExtensionReport }
  | { phase: 'error'; message: string };

export function useSiteExtensionCheck(
  target: () => PhpSiteInspectionInput | null,
  revision: () => unknown,
  check: RuntimeService['checkPhpSiteExtensions'],
  describeError: (cause: unknown, fallback: string) => string,
) {
  const state = shallowRef<ExtensionCheckState>({ phase: 'idle' });
  let sequence = 0;

  async function run() {
    const input = target();
    if (!input || state.value.phase === 'pending') return;
    const request = ++sequence;
    state.value = { phase: 'pending' };
    try {
      const report = await check(input);
      if (request === sequence) state.value = { phase: 'ready', report };
    } catch (cause) {
      if (request === sequence) state.value = { phase: 'error', message: describeError(cause, '无法检查 Composer 扩展需求') };
    }
  }

  function cancel() {
    if (state.value.phase !== 'pending') return;
    sequence++;
    state.value = { phase: 'cancelled' };
  }

  watch(() => JSON.stringify([target(), revision()]), () => {
    sequence++;
    if (state.value.phase !== 'idle') state.value = { phase: 'stale' };
  }, { flush: 'sync' });
  onScopeDispose(() => { sequence++; });
  return { state, run, cancel };
}

const extensionStatusOrder: Record<PhpSiteExtensionStatus, number> = {
  missing: 0, versionMismatch: 1, needsReview: 2, satisfied: 3,
};

export function groupSiteExtensionRequirements(
  requirements: PhpSiteExtensionRequirement[],
  includeDevelopment: boolean,
) {
  const groups = new Map<string, {
    extension: string;
    status: PhpSiteExtensionStatus;
    declarations: PhpSiteExtensionRequirement[];
  }>();
  for (const requirement of requirements) {
    if (requirement.devOnly && !includeDevelopment) continue;
    const extension = requirement.extension.toLowerCase().replace(/^ext-/, '');
    const group = groups.get(extension);
    if (!group) {
      groups.set(extension, { extension, status: requirement.status, declarations: [requirement] });
      continue;
    }
    if (group.declarations.some(({ constraint, source, devOnly, status, installedVersion }) =>
      constraint === requirement.constraint && source === requirement.source && devOnly === requirement.devOnly
      && status === requirement.status && installedVersion === requirement.installedVersion)) continue;
    group.declarations.push(requirement);
    if (extensionStatusOrder[requirement.status] < extensionStatusOrder[group.status]) group.status = requirement.status;
  }
  return [...groups.values()].sort((first, second) => extensionStatusOrder[first.status] - extensionStatusOrder[second.status]
    || first.extension.localeCompare(second.extension));
}
