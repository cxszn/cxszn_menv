export interface PhpIniDiagnostic {
  line: number;
  code: 'NUL_BYTE' | 'INVALID_SECTION' | 'INVALID_DIRECTIVE' | 'DUPLICATE_DIRECTIVE' | 'TRUNCATED_INPUT';
  message: string;
  severity: 'warning' | 'error';
}

export interface PhpIniValidationResult {
  valid: boolean;
  diagnostics: PhpIniDiagnostic[];
}

type ExtensionDirective = 'extension' | 'zend_extension';

export interface PhpIniExtension {
  name: string;
  fileName: string | null;
  directive: ExtensionDirective;
  active: number;
  dllPath?: string;
  customPath?: true;
}

interface IniAssignment {
  indent: string;
  comment: string;
  name: string;
  key: string;
  equals: string;
  value: string;
  rawValue: string;
  quote: string;
  suffix: string;
}

interface IniLine {
  text: string;
  eol: string;
  conditional: boolean;
  section?: string;
  assignment?: IniAssignment;
  ignored?: boolean;
}

const sectionPattern = /^\[([^\]]*)\][ \t]*(?:;.*)?$/;
const assignmentPattern = /^([ \t]*)(;+[ \t]*|#[ \t]*)?([A-Za-z_][\w.-]*(?:\[[^\]]*\])?)([ \t]*=[ \t]*)(.*)$/;

function scanValue(text: string, quote = '') {
  for (let index = 0; index < text.length; index++) {
    const char = text[index];
    if (quote === '"' && char === '\\' && /["\\$]/.test(text[index + 1] ?? '')) {
      index++;
    } else if (quote) {
      if (char === quote) quote = '';
    } else if (char === '"' || char === "'") {
      quote = char;
    } else if (char === ';') {
      return { end: index, quote };
    }
  }
  return { end: text.length, quote };
}

function parseIni(content: string) {
  const bom = content.startsWith('\uFEFF') ? '\uFEFF' : '';
  const parts = content.slice(bom.length).split(/(\r\n|\n|\r)/);
  const lines: IniLine[] = [];
  let conditional = false;
  let quote = '';
  let quoteStart: number | null = null;
  for (let index = 0; index < parts.length; index += 2) {
    if (index === parts.length - 1 && !parts[index]) break;
    const text = parts[index]!;
    const row: IniLine = { text, eol: parts[index + 1] ?? '', conditional };
    lines.push(row);

    if (quote) {
      quote = scanValue(text, quote).quote;
      if (!quote) quoteStart = null;
      row.ignored = true;
      continue;
    }
    const section = sectionPattern.exec(text.trim());
    if (section) {
      row.section = section[1]!.trim();
      conditional = /^\s*(?:PATH|HOST)\s*=/i.test(row.section);
      row.conditional = conditional;
      continue;
    }
    const match = assignmentPattern.exec(text);
    if (!match) continue;
    const [, indent = '', comment = '', name = '', equals = '', rawValue = ''] = match;
    const scanned = scanValue(rawValue);
    if (scanned.quote && !comment) {
      quote = scanned.quote;
      quoteStart = lines.length;
    }
    const valueText = rawValue.slice(0, scanned.end).trimEnd();
    const quoted = /^("(?:[^"\\]|\\.)*"|'[^']*')$/.test(valueText);
    const quoteChar = quoted ? valueText[0]! : '';
    const value = quoted ? valueText.slice(1, -1) : valueText;
    row.assignment = {
      indent,
      comment,
      name,
      key: name.toLowerCase(),
      equals,
      value: quoteChar === '"' ? value.replace(/\\(["\\$])/g, '$1') : value,
      rawValue: valueText,
      quote: quoteChar,
      suffix: rawValue.slice(valueText.length),
    };
  }
  return { bom, lines, quoteStart };
}

function isExtensionDirective(key: string): key is ExtensionDirective {
  return key === 'extension' || key === 'zend_extension';
}

function extensionName(value: string): string | undefined {
  const file = value.split(/[\\/]/).at(-1)?.toLowerCase() ?? '';
  const name = file.replace(/^php_/, '').replace(/\.dll$/, '');
  return /^[a-z0-9_-][a-z0-9_.-]*$/.test(name) ? name : undefined;
}

/** Check visible text structure without executing PHP or restricting extension-specific keys. */
export function validatePhpIni(content: string, truncated = false): PhpIniValidationResult {
  const diagnostics: PhpIniDiagnostic[] = [];
  if (truncated) {
    diagnostics.push({
      line: 0,
      code: 'TRUNCATED_INPUT',
      message: '当前预览不完整，无法验证完整配置。',
      severity: 'warning',
    });
  }
  if (content.includes('\0')) {
    diagnostics.push({
      line: 0,
      code: 'NUL_BYTE',
      message: '文件包含 NUL 字节，无法保存为文本配置。',
      severity: 'error',
    });
  }

  const { lines, quoteStart } = parseIni(content);
  if (quoteStart) {
    diagnostics.push({
      line: quoteStart, code: 'INVALID_DIRECTIVE', message: '配置值的引号未闭合。', severity: 'error',
    });
  }
  const sections = new Map<string, Set<string>>();
  let section = '';
  lines.forEach((row, index) => {
    const line = index + 1;
    const value = row.text.trim();
    if (row.ignored || !value || value.startsWith(';') || value.startsWith('#')) return;
    if (value.startsWith('[')) {
      if (row.section) {
        section = row.section.toLowerCase();
      } else {
        diagnostics.push({ line, code: 'INVALID_SECTION', message: '配置节必须使用 [section] 格式。', severity: 'error' });
      }
      return;
    }
    const assignment = row.assignment;
    if (!assignment) {
      diagnostics.push({ line, code: 'INVALID_DIRECTIVE', message: '配置行应使用 name = value 格式。', severity: 'error' });
      return;
    }
    // PHP accepts multiple extension directives and array entries.
    const key = isExtensionDirective(assignment.key)
      ? assignment.key + '=' + (extensionName(assignment.value) ?? assignment.value)
      : assignment.key;
    if (key.endsWith('[]')) return;
    const keys = sections.get(section) ?? new Set<string>();
    if (keys.has(key)) {
      diagnostics.push({ line, code: 'DUPLICATE_DIRECTIVE', message: '配置节中重复出现 “' + assignment.name + '”。', severity: 'warning' });
    }
    keys.add(key);
    sections.set(section, keys);
  });

  return { valid: diagnostics.every(({ severity }) => severity !== 'error'), diagnostics };
}

function getExtensionDirectory(lines: IniLine[]) {
  for (let index = lines.length - 1; index >= 0; index--) {
    const row = lines[index]!;
    if (!row.conditional && row.assignment?.key === 'extension_dir' && !row.assignment.comment) return row;
  }
}

function normalizedPath(value: string): string {
  return value.replace(/[\\/]+/g, '/').replace(/\/$/, '').toLowerCase();
}

function usesDefaultDirectory(value: string): boolean {
  return /^(?:(?:\.\/)?ext)?$/.test(normalizedPath(value));
}

function hasPath(value: string): boolean {
  return /[\\/:]/.test(value);
}

function quotePhpIniPath(path: string, quote?: string): string {
  if (quote === "'" && !path.includes("'")) return "'" + path + "'";
  return '"' + path.replace(/\\(?=\$)|\$/g, '\\$&') + '"';
}

const imagickIniPath = '"${MENV_IMAGICK_DIR}\\php_imagick.dll"';
const isPrivateImagickPath = (path: string) => /[\\/]ext[\\/]menv-imagick[\\/]php_imagick\.dll$/i.test(path);

function matchesManagedDll(assignment: IniAssignment, dllPath: string): boolean {
  return normalizedPath(assignment.value) === normalizedPath(dllPath)
    || isPrivateImagickPath(dllPath) && assignment.rawValue === imagickIniPath;
}

export function getPhpIniExtensions(content: string, files: string[], directory: string, managedDlls: string[] = []): PhpIniExtension[] {
  const extensions = new Map<string, PhpIniExtension>();
  const { lines } = parseIni(content);
  const defaultDir = getExtensionDirectory(lines)?.assignment?.value ?? '';
  for (const fileName of files) {
    const name = extensionName(fileName);
    if (!name) continue;
    extensions.set(name, {
      name, fileName, directive: /^(?:opcache|xdebug)(?:[-.]|$)/.test(name) ? 'zend_extension' : 'extension', active: 0,
    });
  }
  for (const dllPath of managedDlls) {
    const name = extensionName(dllPath);
    if (name) extensions.set(name, {
      name, fileName: dllPath.split(/[\\/]/).at(-1)!, dllPath, directive: 'extension', active: 0,
    });
  }
  for (const { assignment, conditional } of lines) {
    if (conditional || !assignment || !isExtensionDirective(assignment.key)) continue;
    const name = extensionName(assignment.value);
    if (!name) continue;
    const entry = extensions.get(name) ?? { name, fileName: null, directive: assignment.key, active: 0 };
    if (assignment.key === 'zend_extension') entry.directive = assignment.key;
    if (!assignment.comment) {
      const target = hasPath(assignment.value) ? normalizedPath(assignment.value).replace(/\/[^/]*$/, '') : normalizedPath(defaultDir);
      entry.active++;
      if (entry.dllPath ? !matchesManagedDll(assignment, entry.dllPath)
        : target && (hasPath(assignment.value) || !usesDefaultDirectory(defaultDir)) && target !== normalizedPath(directory)) {
        entry.customPath = true;
      }
    }
    if (entry.fileName || entry.active) extensions.set(name, entry);
  }
  return [...extensions.values()].sort((first, second) => first.name.localeCompare(second.name));
}

export function togglePhpIniExtension(content: string, extension: PhpIniExtension, directory: string, enabled: boolean): string {
  const { bom, lines, quoteStart } = parseIni(content);
  const named = lines.filter(({ assignment, conditional }) =>
    !conditional && assignment && isExtensionDirective(assignment.key) && extensionName(assignment.value) === extension.name,
  );
  const privateImagick = extension.name === 'imagick' && extension.dllPath && isPrivateImagickPath(extension.dllPath);
  const matching = privateImagick ? named.filter(({ assignment }) => matchesManagedDll(assignment!, extension.dllPath!)) : named;
  if (!enabled) {
    for (const line of matching) {
      const assignment = line.assignment!;
      if (assignment.comment) continue;
      line.text = assignment.indent + ';' + line.text.slice(assignment.indent.length);
    }
  } else {
    if (!extension.fileName || !directory || quoteStart || named.some(({ assignment }) => !assignment!.comment)) return content;
    const eol = content.match(/\r\n|\n|\r/)?.[0] ?? '\r\n';
    const originalDir = getExtensionDirectory(lines);
    const dirValue = originalDir?.assignment?.value ?? '';
    const dllPath = extension.dllPath ?? directory + '\\' + extension.fileName;
    const template = matching.find(({ assignment }) => assignment?.key === extension.directive
      && ((!extension.dllPath && !hasPath(assignment.value)) || matchesManagedDll(assignment, dllPath)));
    const assignment = template?.assignment;
    const explicitPath = assignment && hasPath(assignment.value);
    const useAbsoluteDll = Boolean(extension.dllPath) || extension.directive === 'zend_extension'
      || (!usesDefaultDirectory(dirValue) && normalizedPath(dirValue) !== normalizedPath(directory));
    const quote = assignment?.quote ?? '';
    const value = privateImagick && /[^\x00-\x7f]/.test(dllPath) ? imagickIniPath
      : useAbsoluteDll ? quotePhpIniPath(dllPath, quote) : quote + extension.fileName + quote;

    const insert = (index: number, text: string) => {
      const hasTrailingNewline = !lines.length || Boolean(lines.at(-1)?.eol);
      if (index && !lines[index - 1]!.eol) lines[index - 1]!.eol = eol;
      lines.splice(index, 0, { text, eol: index < lines.length || hasTrailingNewline ? eol : '', conditional: false });
    };
    if (!explicitPath && !useAbsoluteDll && usesDefaultDirectory(dirValue)) {
      if (originalDir?.assignment) {
        const { indent, name, equals, quote, suffix } = originalDir.assignment;
        originalDir.text = indent + name + equals + quotePhpIniPath(directory, quote) + suffix;
      } else {
        insert(lines[0]?.section?.toLowerCase() === 'php' ? 1 : 0, 'extension_dir = ' + quotePhpIniPath(directory));
      }
    }
    if (template && assignment) {
      template.text = explicitPath && !privateImagick
        ? assignment.indent + template.text.slice(assignment.indent.length + assignment.comment.length)
        : assignment.indent + assignment.name + assignment.equals + value + assignment.suffix;
    } else {
      const conditionalStart = lines.findIndex(({ conditional }) => conditional);
      insert(conditionalStart < 0 ? lines.length : conditionalStart, extension.directive + ' = ' + value);
    }
  }
  return bom + lines.map(({ text, eol }) => text + eol).join('');
}

/** Textarea values normalize line endings. Keep the untouched prefix and suffix verbatim. */
export function updatePhpIniText(previous: string, edited: string): string {
  const normalized = previous.replace(/\r\n?/g, '\n');
  let start = 0;
  while (start < normalized.length && normalized[start] === edited[start]) start++;
  let unchangedTail = 0;
  while (unchangedTail < Math.min(normalized.length, edited.length) - start
    && normalized[normalized.length - unchangedTail - 1] === edited[edited.length - unchangedTail - 1]) {
    unchangedTail++;
  }

  let previousStart = start;
  let previousEnd = normalized.length - unchangedTail;
  for (const match of previous.matchAll(/\r\n/g)) {
    if (match.index < previousStart) previousStart++;
    if (match.index < previousEnd) previousEnd++;
  }
  const eol = previous.match(/\r\n|\n|\r/)?.[0] ?? '\r\n';
  return previous.slice(0, previousStart) + edited.slice(start, edited.length - unchangedTail).replace(/\n/g, eol) + previous.slice(previousEnd);
}
