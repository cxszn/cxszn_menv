import type { PhpIniResult, PhpIniSaveOptions } from '../types/runtime';

export type LegacyIniChoice = 'local' | 'legacy';
export type IniCreation = 'template' | 'blank';

export function phpIniSaveInput(source: PhpIniResult | null, state: {
  draft: string;
  creating: IniCreation | null;
  external: boolean;
  externalConfirmed: boolean;
  legacyChoice: LegacyIniChoice | null;
}): { content: string; options: PhpIniSaveOptions } | null {
  if (!source?.targetPath || source.truncated) return null;

  if (source.project && !source.path) {
    if (state.creating !== 'template' || !source.template) return null;
    return { content: source.template.content, options: { externalConfirmed: false, legacy: null } };
  }

  const external = !source.project && state.external;
  if (external && !state.externalConfirmed) return null;
  const externalConfirmed = external && state.externalConfirmed;
  const legacy = source.project ? null : source.legacy;
  if (legacy) {
    if (!state.legacyChoice || (state.legacyChoice === 'local' && !source.path)) return null;
    return {
      content: state.legacyChoice === 'local' ? source.content : legacy.content,
      options: { externalConfirmed, legacy: { path: legacy.path, sha256: legacy.sha256 } },
    };
  }

  if (source.path) {
    if (state.creating || state.draft === source.content) return null;
  } else if (!state.creating || (state.creating === 'template' && !source.template)) {
    return null;
  }
  return { content: state.draft, options: { externalConfirmed, legacy: null } };
}

export function getPhpIniDifferences(legacyText: string, localText: string) {
  const legacy = legacyText ? legacyText.split(/\r\n|\n|\r/) : [];
  const local = localText ? localText.split(/\r\n|\n|\r/) : [];
  const rows: { file: LegacyIniChoice; line: number; text: string }[] = [];
  const limit = 120;
  let oldIndex = 0;
  let newIndex = 0;

  while ((oldIndex < legacy.length || newIndex < local.length) && rows.length < limit) {
    const oldLine = legacy[oldIndex];
    const newLine = local[newIndex];
    if (oldLine === newLine) {
      oldIndex++;
      newIndex++;
      continue;
    }

    // shortcut: aligns nearby edits only; use a full diff if long moved blocks need alignment.
    const oldMatch = newLine === undefined ? 0 : legacy.slice(oldIndex + 1, oldIndex + 13).indexOf(newLine) + 1;
    const newMatch = oldLine === undefined ? 0 : local.slice(newIndex + 1, newIndex + 13).indexOf(oldLine) + 1;
    if (oldLine !== undefined && (!newMatch || (oldMatch && oldMatch <= newMatch))) {
      rows.push({ file: 'legacy', line: ++oldIndex, text: oldLine });
    }
    if (newLine !== undefined && (!oldMatch || (newMatch && newMatch < oldMatch))) {
      rows.push({ file: 'local', line: ++newIndex, text: newLine });
    }
  }

  return {
    rows: rows.slice(0, limit),
    omitted: rows.length > limit || oldIndex < legacy.length || newIndex < local.length,
  };
}
