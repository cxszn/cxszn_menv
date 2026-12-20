import { createHash, createPublicKey, verify } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { lstat, mkdir, readFile, writeFile } from 'node:fs/promises';
import { dirname, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { stableStringify } from '../../packages/core/src/hash.ts';

const root = resolve(import.meta.dirname, '../..');
const json = (name) => JSON.parse(readFileSync(resolve(root, name), 'utf8'));
const target = resolve(root, 'runtime-cache/composer/composer.phar');
const sha256 = (data) => createHash('sha256').update(data).digest('hex');

export function checkCatalog(catalog, now = Date.now()) {
  const trust = json('catalog/trust/runtime-root.json');
  const key = trust.keys.find((item) => item.key_id === catalog.signature?.key_id);
  if (trust.purpose !== 'runtime-catalog' || !key || key.revoked || key.algorithm !== 'ed25519'
    || catalog.signature.algorithm !== key.algorithm
    || !(Date.parse(key.not_before) <= now && now < Date.parse(key.not_after))) {
    throw new Error('Composer 清单签名密钥不受信任或不在有效期内。');
  }
  const publicKey = createPublicKey({ format: 'jwk', key: { kty: 'OKP', crv: 'Ed25519', x: key.public_key } });
  const payload = stableStringify({ ...catalog, signature: null });
  if (!verify(null, Buffer.from(payload), publicKey, Buffer.from(catalog.signature.value, 'base64url'))) {
    throw new Error('Composer 清单签名无效。');
  }
  if (catalog.schema_version !== '1' || catalog.catalog_id !== 'composer-official' || catalog.revoked !== false
    || !(Date.parse(catalog.generated_at) <= now && now < Date.parse(catalog.expires_at))
    || catalog.platform !== 'windows' || catalog.arch !== 'x86_64'
    || catalog.min_app_version.localeCompare(json('apps/tauri/package.json').version, 'en', { numeric: true }) > 0
    || !/^\d+\.\d+\.\d+$/.test(catalog.version) || catalog.min_php_version !== '7.2.5'
    || catalog.url !== `https://getcomposer.org/download/${catalog.version}/composer.phar`
    || !Number.isSafeInteger(catalog.size_bytes) || catalog.size_bytes < 1 || catalog.size_bytes > 8 * 1024 * 1024) {
    throw new Error('Composer 清单已过期或不符合 Windows x64 构建要求。');
  }
}

export function checkPhar(catalog, bytes) {
  if (bytes.length !== catalog.size_bytes || sha256(bytes) !== catalog.sha256) {
    throw new Error('Composer 文件大小或摘要不匹配，请核对缓存及清单。');
  }
  const tags = readFileSync(resolve(root, 'catalog/trust/composer-releases.pub'), 'utf8');
  // https://composer.github.io/pubkeys.html publishes the fingerprint without whitespace.
  if (sha256(tags.replace(/\s/g, '')) !== '57815ba27e54dc317ecc7cc5573090d087719ba68f3bb7234e5d42d084a14642'
    || !verify('sha384', bytes, tags, Buffer.from(catalog.release_signature, 'base64'))) {
    throw new Error('Composer 官方发行签名无效。');
  }
}

async function prepare(verifyOnly) {
  const catalog = json('catalog/manifests/composer-official.json');
  checkCatalog(catalog);
  for (const path of [dirname(dirname(target)), dirname(target), target]) {
    const item = await lstat(path).catch((e) => { if (e.code !== 'ENOENT') throw e; });
    if (!item) continue;
    if (path !== target && item.isDirectory()) continue;
    if (path !== target || !item.isFile() || item.size !== catalog.size_bytes) throw new Error('Composer 缓存路径或大小异常。');
    checkPhar(catalog, await readFile(target));
    return catalog.version;
  }
  if (verifyOnly) throw new Error('缺少官方 Composer，请先执行 node scripts/catalog/prepare-composer.mjs');
  const response = await fetch(catalog.url, { redirect: 'error', signal: AbortSignal.timeout(60000) });
  if (response.status !== 200 || !response.body) throw new Error(`Composer 下载失败，HTTP ${response.status}`);
  const bytes = Buffer.alloc(catalog.size_bytes);
  let offset = 0;
  for await (const part of response.body) {
    if (offset + part.length > bytes.length) throw new Error('Composer 下载超出清单大小。');
    bytes.set(part, offset);
    offset += part.length;
  }
  checkPhar(catalog, bytes.subarray(0, offset));
  await mkdir(dirname(target), { recursive: true });
  await writeFile(target, bytes, { flag: 'wx' });
  return catalog.version;
}

if (process.argv[1] && relative(process.argv[1], fileURLToPath(import.meta.url)) === '') {
  const args = process.argv.slice(2);
  if (args.length > 1 || (args.length && args[0] !== '--verify')) throw new Error('Usage: prepare-composer.mjs [--verify]');
  console.log(`Composer ${await prepare(args[0] === '--verify')} verified (catalog, size, SHA-256, upstream signature).`);
}
