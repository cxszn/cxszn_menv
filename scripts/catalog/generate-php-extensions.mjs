#!/usr/bin/env node
// Run on Windows with an audited directory of official ZIPs. Never create or replace signing keys.
import { execFileSync } from 'node:child_process';
import { createHash, createPublicKey, sign, verify } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { stableStringify } from '../../packages/core/src/hash.ts';

const addImagick = process.argv[4] === '--add-imagick';
if (process.argv.length !== (addImagick ? 5 : 4) || process.argv[2] !== '--sign' || process.platform !== 'win32') {
  throw new Error('Windows usage: node scripts/catalog/generate-php-extensions.mjs --sign <reviewed-zip-directory> [--add-imagick]');
}
const root = resolve(import.meta.dirname, '../..');
const tar = resolve(process.env.SystemRoot, 'System32/tar.exe');
const digest = (bytes) => createHash('sha256').update(bytes).digest('hex');
const releases = {
  apcu: ['5.1.28', '5.1.27'], igbinary: ['3.2.16'], mongodb: ['2.6.0'],
  redis: ['6.3.0'], xdebug: ['3.5.3'], yaml: ['2.3.0'], imagick: ['3.8.1'],
};
const builds = { '8.3': ['20230831', 'vs16'], '8.4': ['20240924', 'vs17'], '8.5': ['20250925', 'vs17'] };

function readEntry(file, name) {
  const bytes = execFileSync(tar, ['-xOf', file, name], { maxBuffer: 8 * 1024 * 1024, timeout: 10000 });
  if (!bytes.length) throw new Error(`Empty archive entry: ${name}`);
  if (name.endsWith('.dll')) {
    const pe = bytes.readUInt32LE(60);
    if (bytes.readUInt16LE(0) !== 0x5a4d || bytes.readUInt32LE(pe) !== 0x4550 || bytes.readUInt16LE(pe + 4) !== 0x8664
      || !(bytes[pe + 23] & 0x20) || bytes.readUInt16LE(pe + 24) !== 0x20b) throw new Error(`Not an x64 DLL: ${name}`);
  }
  return bytes;
}

function imagickRuntime(file, entries) {
  const files = entries.filter((n) => (n !== 'php_imagick.dll' && /\.dll$/i.test(n)) || ['LICENSE', 'LICENSE.ImageMagick'].includes(n)).sort();
  if (files.length !== 169 || !['LICENSE', 'LICENSE.ImageMagick', 'CORE_RL_MagickCore_.dll', 'CORE_RL_MagickWand_.dll'].every((n) => files.includes(n))
    || files.some((n) => !/^(?:(?:CORE_RL_|IM_MOD_RL_)[A-Za-z0-9_+-]+_\.dll|FILTER_analyze_\.dll|LICENSE(?:\.ImageMagick)?)$/.test(n))) {
    throw new Error('Unexpected ImageMagick library or license layout');
  }
  return files.map((name) => {
    const data = readEntry(file, name);
    return { name, size_bytes: data.length, sha256: digest(data) };
  });
}

async function inspect(name, version, php, flavor) {
  const [api, compiler] = builds[php];
  const extension_build = `API${api},${flavor.toUpperCase()},${compiler.toUpperCase()}`;
  const artifact_id = `php_${name}-${version}-${php}-${flavor}-${compiler}-x64`;
  const dll_name = `php_${name}.dll`;
  const file = resolve(process.argv[3], `${artifact_id}.zip`);
  const url = `https://downloads.php.net/~windows/pecl/releases/${name}/${version}/${artifact_id}.zip`;
  const zip = await readFile(file);
  const response = await fetch(url, { redirect: 'error', signal: AbortSignal.timeout(60000) });
  const imagick = name === 'imagick';
  if (response.status !== 200 || zip.length > (imagick ? 32 : 8) * 1024 * 1024 || !zip.length
    || Number(response.headers.get('content-length')) !== zip.length) throw new Error(`Unexpected size or status for ${artifact_id}`);
  let offset = 0;
  for await (const part of response.body) {
    if (!zip.subarray(offset, offset + part.length).equals(part)) throw new Error(`Changed ZIP: ${artifact_id}`);
    offset += part.length;
  }
  if (offset !== zip.length) throw new Error(`Incomplete ZIP: ${artifact_id}`);
  const entries = execFileSync(tar, ['-tf', file], { encoding: 'utf8', timeout: 10000 }).trim().split(/\r?\n/);
  // These four audited YAML builds do not import the extra library included in their ZIP.
  const ignored = name === 'yaml' && version === '2.3.0' && { '8.4': 'libxml2.dll', '8.5': 'libzstd.dll' }[php];
  const dlls = entries.filter((path) => /\.dll$/i.test(path)).sort();
  if (entries.length > (imagick ? 400 : 64) || new Set(entries.map((n) => n.toLowerCase())).size !== entries.length
    || entries.some((path) => !/^[a-zA-Z0-9_+.-]+(?:\/[a-zA-Z0-9_+.-]+)*\/?$/.test(path) || path.split('/').some((p) => p.endsWith('.')))
    || !dlls.includes(dll_name) || (!imagick && dlls.join() !== [ignored, dll_name].filter(Boolean).join())) throw new Error(`Unexpected archive layout: ${artifact_id}`);
  const dll = readEntry(file, dll_name);
  const runtime_files = imagick ? imagickRuntime(file, entries) : undefined;
  if (!dll.includes(extension_build + '\0') || (name === 'xdebug' && !dll.includes(extension_build.replace('API', 'API4') + '\0'))
    || !(await readFile(file)).equals(zip)) throw new Error(`Unexpected DLL or changed archive: ${artifact_id}`);
  return {
    artifact_id, name, version, php_version: php, thread_safety: flavor, arch: 'x86_64', compiler, extension_build,
    zend_extension: name === 'xdebug', url, size_bytes: zip.length, sha256: digest(zip),
    dll_name, dll_size_bytes: dll.length, dll_sha256: digest(dll), ...(imagick ? { runtime_files } : {}),
  };
}

const output = resolve(root, 'catalog/manifests/php-extensions-official.json');
const catalog = {
  schema_version: '1', catalog_id: 'php-extensions-official', catalog_revision: 3, platform: 'windows',
  generated_at: '2026-12-20T00:00:00.000Z', expires_at: '2027-03-19T00:00:00.000Z', signature: null,
  policy: {
    min_app_version: '0.0.2', revoked_artifact_ids: [],
    min_versions: Object.fromEntries(Object.entries(releases).map(([name, versions]) => [name, versions.at(-1)])),
  },
  artifacts: [],
};
const trust = JSON.parse(await readFile(resolve(root, 'catalog/trust/runtime-root.json'), 'utf8'));
const key = trust.keys.find((item) => item.key_id === 'cxszn-menv-runtime-dev-2026');
const now = Date.now();
if (trust.purpose !== 'runtime-catalog' || !key || key.revoked || key.algorithm !== 'ed25519'
  || !(Date.parse(key.not_before) <= Date.parse(catalog.generated_at) && Date.parse(catalog.generated_at) <= now
    && now < Date.parse(catalog.expires_at) && Date.parse(catalog.expires_at) <= Date.parse(key.not_after))) {
  throw new Error('Catalog or signing key outside its validity window');
}
const publicKey = createPublicKey({ format: 'jwk', key: { kty: 'OKP', crv: 'Ed25519', x: key.public_key } });
if (addImagick) {
  const previous = JSON.parse(await readFile(output, 'utf8'));
  if (previous.catalog_id !== catalog.catalog_id || previous.catalog_revision !== 2 || previous.artifacts.length !== 42
    || previous.signature.key_id !== key.key_id || previous.signature.algorithm !== key.algorithm
    || !verify(null, Buffer.from(stableStringify({ ...previous, signature: null })), publicKey, Buffer.from(previous.signature.value, 'base64url'))) {
    throw new Error('A trusted revision 2 catalog is required to add Imagick');
  }
  catalog.artifacts = previous.artifacts;
  catalog.policy = previous.policy;
  catalog.policy.min_versions.imagick = releases.imagick[0];
}
for (const [name, versions] of Object.entries(releases)) {
  if (addImagick && name !== 'imagick') continue;
  for (const version of versions) {
    for (const php of Object.keys(builds)) {
      catalog.artifacts.push(...await Promise.all(['nts', 'ts'].map((flavor) => inspect(name, version, php, flavor))));
    }
  }
}
const payload = Buffer.from(stableStringify(catalog));
const signature = sign(null, payload, await readFile(resolve(root, 'catalog/private/runtime-root-dev.pem')));
if (!verify(null, payload, publicKey, signature)) throw new Error('Untrusted catalog signing key');
catalog.signature = { algorithm: key.algorithm, key_id: key.key_id, value: signature.toString('base64url') };
await writeFile(output, JSON.stringify(catalog, null, 2) + '\n');
console.log(`Verified and signed ${catalog.artifacts.length} extension packages`);
