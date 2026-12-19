import { describe, expect, it } from 'vitest';
import type { PhpIniResult } from '../types/runtime';
import { getPhpIniDifferences, phpIniSaveInput, type IniCreation } from './phpIniDrawerState';

const path = 'C:\\PHP\\php.ini';
const legacy = { path: 'C:\\MEnv\\php-ini\\php.ini', content: 'memory_limit=128M\r\n', sha256: 'b'.repeat(64) };
const source: PhpIniResult = {
  runtimeId: 'php-8.2.26', path, targetPath: path, content: 'memory_limit=256M\r\n',
  sourceSha256: 'a'.repeat(64), truncated: false, extensionDir: 'C:\\PHP\\ext', extensions: [],
};
const state = { draft: 'memory_limit=512M', creating: null as IniCreation | null, external: false, externalConfirmed: false, legacyChoice: null };
const missing = { ...source, path: null, sourceSha256: null, content: '' };
const template = { path: 'C:\\PHP\\php.ini-development', content: 'memory_limit=384M\r\n', sha256: 'c'.repeat(64) };
const project = { projectRoot: 'C:\\Website', runDirectory: 'public' };
const projectPath = 'C:\\Website\\.cxszn_menv\\php.ini';

describe('local php.ini drawer', () => {
  it('requires separate confirmation for an external file before preparing the save plan', () => {
    expect(phpIniSaveInput(source, { ...state, external: true })).toBeNull();
    expect(phpIniSaveInput(source, { ...state, external: true, externalConfirmed: true })).toEqual({
      content: state.draft, options: { externalConfirmed: true, legacy: null },
    });
  });

  it('requires an explicit create action for a missing file, including an empty configuration', () => {
    expect(phpIniSaveInput(missing, state)).toBeNull();
    expect(phpIniSaveInput({ ...missing, template }, { ...state, draft: '', creating: 'blank' })?.content).toBe('');
    expect(phpIniSaveInput(missing, { ...state, creating: 'template' })).toBeNull();
    expect(phpIniSaveInput({ ...missing, template }, { ...state, creating: 'template', external: true })).toBeNull();
    expect(phpIniSaveInput({ ...missing, template }, { ...state, creating: 'template' })?.content).toBe(state.draft);
  });

  it('creates a missing project configuration only from the version original, without third-party editing permission', () => {
    const projectSource = { ...missing, project, targetPath: projectPath, template: { ...template, path } };
    expect(phpIniSaveInput(projectSource, { ...state, creating: 'blank' })).toBeNull();
    expect(phpIniSaveInput({ ...projectSource, template: null }, { ...state, creating: 'template' })).toBeNull();
    expect(phpIniSaveInput(projectSource, { ...state, creating: 'template', external: true })).toEqual({
      content: template.content, options: { externalConfirmed: false, legacy: null },
    });
    expect(phpIniSaveInput({ ...projectSource, path: projectPath }, { ...state, creating: 'template' })).toBeNull();
  });

  it('allows edits to an existing project configuration through the ordinary save input', () => {
    expect(phpIniSaveInput({ ...source, project, path: projectPath, targetPath: projectPath }, { ...state, external: true })).toEqual({
      content: state.draft, options: { externalConfirmed: false, legacy: null },
    });
  });

  it('requires a legacy choice and sends the chosen file verbatim with the old file binding', () => {
    const conflict = { ...source, legacy };
    const binding = { path: legacy.path, sha256: legacy.sha256 };
    expect(phpIniSaveInput(conflict, state)).toBeNull();
    expect(phpIniSaveInput(conflict, { ...state, legacyChoice: 'local' })).toEqual({
      content: source.content, options: { externalConfirmed: false, legacy: binding },
    });
    expect(phpIniSaveInput(conflict, { ...state, legacyChoice: 'legacy', external: true })).toBeNull();
    expect(phpIniSaveInput(conflict, { ...state, legacyChoice: 'legacy', external: true, externalConfirmed: true })).toEqual({
      content: legacy.content, options: { externalConfirmed: true, legacy: binding },
    });
    expect(phpIniSaveInput({ ...conflict, path: null }, { ...state, legacyChoice: 'local' })).toBeNull();
  });

  it('shows changed lines with each file’s own line numbers and keeps lines aligned after an insertion', () => {
    expect(getPhpIniDifferences('a=1\r\nb=2\r\nlast=4\r\n', 'a=1\r\nnew=3\r\nb=2\r\nlast=5\r\n').rows).toEqual([
      { file: 'local', line: 2, text: 'new=3' },
      { file: 'legacy', line: 3, text: 'last=4' },
      { file: 'local', line: 4, text: 'last=5' },
    ]);
  });

  it('bounds the preview and indicates when some lines are omitted', () => {
    const local = Array.from({ length: 200 }, (_, i) => `a=${i}`).join('\n');
    const result = getPhpIniDifferences('', local);
    expect(result.rows).toHaveLength(120);
    expect(result.omitted).toBe(true);
  });
});
