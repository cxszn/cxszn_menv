import { describe, expect, it } from 'vitest';
import { getPhpIniExtensions, togglePhpIniExtension, updatePhpIniText, validatePhpIni } from './phpIni';

describe('php.ini validation', () => {
  it('accepts comments, sections and ordinary directives', () => {
    expect(validatePhpIni('; comment\n[PHP]\nmemory_limit = 256M\nextension=\"curl\"')).toMatchObject({
      valid: true,
      diagnostics: [],
    });
  });

  it('reports malformed directives and empty sections as errors', () => {
    const result = validatePhpIni('[PHP]\nnot a directive\n[]');
    expect(result.valid).toBe(false);
    expect(result.diagnostics.map((diagnostic) => diagnostic.code)).toEqual([
      'INVALID_DIRECTIVE',
      'INVALID_SECTION',
    ]);
  });

  it('keeps duplicate keys as warnings and marks truncated input incomplete', () => {
    const result = validatePhpIni('[PHP]\nlog_errors=On\nlog_errors=Off', true);
    expect(result.valid).toBe(true);
    expect(result.diagnostics.map((diagnostic) => diagnostic.code)).toEqual([
      'TRUNCATED_INPUT',
      'DUPLICATE_DIRECTIVE',
    ]);
  });

  it('accepts section comments and extension lists and reports duplicate loads', () => {
    const result = validatePhpIni('[PHP] ; settings\r\nextension=curl\nextension=mbstring\nextension="PHP_CURL.DLL"');
    expect(result.valid).toBe(true);
    expect(result.diagnostics.map(({ line, code }) => ({ line, code }))).toEqual([
      { line: 4, code: 'DUPLICATE_DIRECTIVE' },
    ]);
  });
});

describe('shared PHP extension draft', () => {
  const directory = 'R:\\Local PHP\\ext';
  const dlls = ['php_curl.dll', 'php_mbstring.dll', 'php_opcache.dll', 'php_xdebug.dll'];

  it('merges real local DLLs and active entries without claiming external files are local', () => {
    const ini = '[PHP]\nextension = "php_curl.dll" ; local\nextension=CURL\n;extension=mbstring\n'
      + 'zend_extension="C:/Custom; PHP/php_xdebug.dll"\nextension=php_other.dll\n';
    expect(getPhpIniExtensions(ini, dlls, directory)).toEqual([
      { name: 'curl', fileName: 'php_curl.dll', directive: 'extension', active: 2 },
      { name: 'mbstring', fileName: 'php_mbstring.dll', directive: 'extension', active: 0 },
      { name: 'opcache', fileName: 'php_opcache.dll', directive: 'zend_extension', active: 0 },
      { name: 'other', fileName: null, directive: 'extension', active: 1 },
      { name: 'xdebug', fileName: 'php_xdebug.dll', directive: 'zend_extension', active: 1, customPath: true },
    ]);
  });

  it('comments every matching load while preserving BOM, spacing and line terminators', () => {
    const ini = '\uFEFF  extension = "php_CURL.dll" ; keep\r\n\tEXTENSION=curl\nextension=mbstring';
    const [curl] = getPhpIniExtensions(ini, dlls, directory);
    expect(togglePhpIniExtension(ini, curl!, directory, false))
      .toBe('\uFEFF  ;extension = "php_CURL.dll" ; keep\r\n\t;EXTENSION=curl\nextension=mbstring');
  });

  it('reuses the first matching template and makes the default relative ext path independent of cwd', () => {
    const ini = '[PHP]\r\nextension_dir = ".\\ext" ; path note\r\n  ; extension = "curl" ; keep\r\n;extension=php_curl.dll\r\n';
    const [curl] = getPhpIniExtensions(ini, dlls, directory);
    expect(togglePhpIniExtension(ini, curl!, directory, true))
      .toBe(`[PHP]\r\nextension_dir = "${directory}" ; path note\r\n  extension = "php_curl.dll" ; keep\r\n;extension=php_curl.dll\r\n`);
  });

  it('updates relative and absolute custom defaults only through the selected absolute DLL path', () => {
    for (const custom of ['.\\third-party', 'S:\\vendor php']) {
      const ini = `extension_dir = "${custom}"\n;zend_extension = opcache ; keep`;
      const opcache = getPhpIniExtensions(ini, dlls, directory).find(({ name }) => name === 'opcache');
      expect(togglePhpIniExtension(ini, opcache!, directory, true))
        .toBe(`extension_dir = "${custom}"\nzend_extension = "${directory}\\php_opcache.dll" ; keep`);
    }
  });

  it('retains single quotes in existing extension directory and extension assignments', () => {
    const ini = "extension_dir = 'ext'\n;extension = 'curl'";
    const [curl] = getPhpIniExtensions(ini, dlls, directory);
    expect(togglePhpIniExtension(ini, curl!, directory, true))
      .toBe("extension_dir = '" + directory + "'\nextension = 'php_curl.dll'");
  });

  it('creates Zend declarations above conditional sections with an absolute DLL path', () => {
    const ini = '[PHP]\r\n[PATH=C:/site]\r\nextension=php_opcache.dll';
    const opcache = getPhpIniExtensions(ini, dlls, directory).find(({ name }) => name === 'opcache');
    expect(opcache?.active).toBe(0);
    expect(togglePhpIniExtension(ini, opcache!, directory, true))
      .toBe(`[PHP]\r\nzend_extension = "${directory}\\php_opcache.dll"\r\n[PATH=C:/site]\r\nextension=php_opcache.dll`);
  });

  it('recognizes versioned Windows Xdebug DLLs as Zend extensions', () => {
    const file = 'php_xdebug-3.4.7-8.3-vs16-x86_64.dll';
    const [xdebug] = getPhpIniExtensions(';zend_extension=' + file, [file], directory);
    expect(xdebug).toMatchObject({ directive: 'zend_extension', fileName: file, active: 0 });
    expect(togglePhpIniExtension(';zend_extension=' + file, xdebug!, directory, true))
      .toBe(`zend_extension="${directory}\\${file}"`);
  });

  it('keeps custom absolute declarations while enabling the DLL in this PHP version', () => {
    const ini = ';extension="T:\\other\\php_curl.dll"';
    const [curl] = getPhpIniExtensions(ini, dlls, directory);
    expect(togglePhpIniExtension(ini, curl!, directory, true)).toBe(
      `extension_dir = "${directory}"\r\n${ini}\r\nextension = php_curl.dll`,
    );
  });

  it('enables a private managed DLL with an absolute path without changing extension_dir or external templates', () => {
    const ini = 'extension_dir = "ext"\n;extension=php_imagick.dll\n;extension="S:\\external\\php_imagick.dll"\n';
    const dllPath = directory + '\\menv-imagick\\php_imagick.dll';
    const extension = { name: 'imagick', fileName: 'php_imagick.dll', directive: 'extension' as const, active: 0, dllPath };
    expect(togglePhpIniExtension(ini, extension, directory, true)).toBe(ini + `extension = "${dllPath}"\n`);
    const dollarPath = 'R:\\Local $PHP\\ext\\menv-imagick\\php_imagick.dll';
    expect(togglePhpIniExtension('', { ...extension, dllPath: dollarPath }, directory, true))
      .toBe('extension = "R:\\Local \\$PHP\\ext\\menv-imagick\\php_imagick.dll"\r\n');
    const active = `extension="${dllPath}"`;
    expect(togglePhpIniExtension(active, { ...extension, active: 1 }, directory, false)).toBe(';' + active);
  });

  it('uses an unescaped child environment variable only for a non-ASCII managed Imagick path', () => {
    const extensionDir = 'D:\\开发环境\\PHP\\ext';
    const dllPath = extensionDir + '\\menv-imagick\\php_imagick.dll';
    const extension = { name: 'imagick', fileName: 'php_imagick.dll', directive: 'extension' as const, active: 0, dllPath };
    const ini = `extension_dir="ext"\n;extension="${dllPath}" ; keep\n`;
    const enabled = 'extension_dir="ext"\nextension="${MENV_IMAGICK_DIR}\\php_imagick.dll" ; keep\n';
    expect(togglePhpIniExtension(ini, extension, extensionDir, true)).toBe(enabled);
    const [parsed] = getPhpIniExtensions(enabled, [], extensionDir, [dllPath]);
    expect(parsed).toMatchObject({ name: 'imagick', dllPath, active: 1 });
    expect(parsed?.customPath).toBeUndefined();
    const disabled = togglePhpIniExtension(enabled, parsed!, extensionDir, false);
    expect(disabled).toBe('extension_dir="ext"\n;extension="${MENV_IMAGICK_DIR}\\php_imagick.dll" ; keep\n');
    expect(togglePhpIniExtension(disabled, extension, extensionDir, true)).toBe(enabled);
    const curl = { ...extension, name: 'curl', fileName: 'php_curl.dll', dllPath: extensionDir + '\\php_curl.dll' };
    expect(togglePhpIniExtension('', curl, extensionDir, true)).toBe(`extension = "${curl.dllPath}"\r\n`);
  });

  it('leaves external same-name and escaped variable declarations untouched when toggling managed Imagick', () => {
    const extensionDir = 'D:\\开发环境\\PHP\\ext';
    const dllPath = extensionDir + '\\menv-imagick\\php_imagick.dll';
    const extension = { name: 'imagick', fileName: 'php_imagick.dll', directive: 'extension' as const, active: 1, dllPath };
    const owned = 'extension="${MENV_IMAGICK_DIR}\\php_imagick.dll"\n';
    const external = 'extension="D:\\Other\\php_imagick.dll"\nextension="\\${MENV_IMAGICK_DIR}\\php_imagick.dll"\nextension=php_curl.dll\n';
    expect(togglePhpIniExtension(owned + external, extension, extensionDir, false)).toBe(';' + owned + external);
    expect(togglePhpIniExtension(external, extension, extensionDir, false)).toBe(external);
    expect(togglePhpIniExtension(external, { ...extension, active: 0 }, extensionDir, true)).toBe(external);
    const [escaped] = getPhpIniExtensions('extension="\\${MENV_IMAGICK_DIR}\\php_imagick.dll"', [], extensionDir, [dllPath]);
    expect(escaped?.customPath).toBe(true);
    const [unowned] = getPhpIniExtensions(owned, [], extensionDir);
    expect(unowned).toMatchObject({ fileName: null, active: 1, customPath: true });
    expect(unowned?.dllPath).toBeUndefined();
  });

  it('keeps extension-looking fragments inside multiline settings untouched', () => {
    const ini = 'vendor.unknown="some value\nextension=curl\nmore text"\nextension=mbstring\n';
    expect(validatePhpIni(ini).valid).toBe(true);
    const [curl] = getPhpIniExtensions(ini, dlls, directory);
    expect(curl?.active).toBe(0);
    expect(togglePhpIniExtension(ini, curl!, directory, true)).toBe(
      `extension_dir = "${directory}"\n${ini}extension = php_curl.dll\n`,
    );
  });

  it('keeps other CRLF and LF boundaries when a textarea edit changes one line', () => {
    expect(updatePhpIniText('a=0\r\nb=0\nc=0\r\n', 'a=0\nb=1\nc=0\n'))
      .toBe('a=0\r\nb=1\nc=0\r\n');
    expect(updatePhpIniText('a=0\r\nb=0', 'a=0\nb=0\nc=0')).toBe('a=0\r\nb=0\r\nc=0');
  });
});
