import { createHash, createPublicKey, sign, verify } from 'node:crypto';
import { createReadStream } from 'node:fs';
import { lstat, readFile, readdir, writeFile } from 'node:fs/promises';
import { basename, join, resolve } from 'node:path';
import { stableStringify } from '../../packages/core/src/hash.ts';

const catalogRoot = resolve(import.meta.dirname, '../../catalog');
const outputName = 'menv-update.json';
const developmentKeyId = 'cxszn-menv-runtime-dev-2026';
const maxAssetBytes = 128 * 1024 * 1024;
const maxVersionPart = 0xffff_ffff;
const fields = {
  schema_version: '1',
  catalog_id: 'menv-windows-update',
  repository: 'cxszn/cxszn_menv',
  platform: 'windows',
  arch: 'x86_64',
  prerelease: true,
  min_app_version: '0.0.3',
  revoked: false,
};
const versionPattern = /^(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)\.(?:0|[1-9]\d*)$/;
const signedHash = /^[0-9a-f]{64}$/;
const releaseHash = /^[0-9a-fA-F]{64}$/;

function isWindowsReleaseVersion(value) {
  return typeof value === 'string' && versionPattern.test(value)
    && value.split('.').every((part) => Number(part) <= maxVersionPart);
}

async function readJson(path) {
  if (!(await lstat(path)).isFile()) throw new Error(`Expected a regular JSON file: ${basename(path)}`);
  const source = await readFile(path, 'utf8');
  try {
    return JSON.parse(source);
  } catch {
    throw new Error(`Invalid JSON: ${basename(path)}`);
  }
}

function assetEntries(manifest, input = false) {
  const nameField = input ? 'name' : 'file_name';
  const hashPattern = input ? releaseHash : signedHash;
  const names = [
    `cxszn_menv_${manifest.version}_x64-setup.exe`,
    `cxszn_menv_${manifest.version}_windows-x64.zip`,
  ];
  if (!Array.isArray(manifest.assets) || manifest.assets.length !== names.length) {
    throw new Error('Expected EXE and ZIP asset entries');
  }
  return names.map((file_name) => {
    const asset = manifest.assets.find((item) => item?.[nameField] === file_name);
    if (!asset || Object.keys(asset).length !== 3 || !Number.isSafeInteger(asset.size_bytes)
      || asset.size_bytes < 1 || asset.size_bytes > maxAssetBytes
      || typeof asset.sha256 !== 'string' || !hashPattern.test(asset.sha256)) {
      throw new Error(`Invalid EXE or ZIP asset entries: ${file_name}`);
    }
    return { file_name, size_bytes: asset.size_bytes, sha256: asset.sha256.toLowerCase() };
  });
}

async function checkAssets(directory, names, assets) {
  for (const { file_name, size_bytes, sha256 } of assets) {
    if (!names.includes(file_name)) throw new Error(`missing release asset: ${file_name}`);
    const path = join(directory, file_name);
    const stat = await lstat(path);
    if (!stat.isFile()) throw new Error(`Expected a regular release asset: ${file_name}`);
    if (stat.size !== size_bytes) throw new Error(`Asset size mismatch: ${file_name}`);
    const hash = createHash('sha256');
    let bytes = 0;
    for await (const chunk of createReadStream(path)) {
      bytes += chunk.length;
      if (bytes > size_bytes) throw new Error(`Asset size mismatch: ${file_name}`);
      hash.update(chunk);
    }
    if (bytes !== size_bytes) throw new Error(`Asset size mismatch: ${file_name}`);
    if (hash.digest('hex') !== sha256) throw new Error(`Asset SHA-256 mismatch: ${file_name}`);
  }
}

async function findKey(id) {
  const trust = await readJson(join(catalogRoot, 'trust/runtime-root.json'));
  const keys = trust?.keys?.filter((key) => key.key_id === id) ?? [];
  const [key] = keys;
  if (trust?.schema_version !== '1' || trust.purpose !== 'runtime-catalog' || keys.length !== 1
    || key.algorithm !== 'ed25519' || key.revoked) {
    throw new Error('No trusted signing key for the update manifest');
  }
  return key;
}

function utcTimestamp(value) {
  const timestamp = Date.parse(value);
  return Number.isFinite(timestamp) && new Date(timestamp).toISOString() === value ? timestamp : NaN;
}

function checkWindow(manifest, key, now) {
  const generated = utcTimestamp(manifest.generated_at);
  const expires = utcTimestamp(manifest.expires_at);
  if (!(Date.parse(key.not_before) <= generated && generated <= now && now < expires
    && expires <= Date.parse(key.not_after))) {
    throw new Error('Update manifest or key outside its validity window');
  }
}

function checkSignature(manifest, key) {
  const publicKey = createPublicKey({ format: 'jwk', key: { kty: 'OKP', crv: 'Ed25519', x: key.public_key } });
  const signature = Buffer.from(manifest.signature.value, 'base64url');
  if (signature.toString('base64url') !== manifest.signature.value
    || !verify(null, Buffer.from(stableStringify({ ...manifest, signature: null })), publicKey, signature)) {
    throw new Error('Update manifest signature verification failed');
  }
}

async function signRelease(directory, names, output) {
  if (names.some((name) => name.toLowerCase() === outputName)) throw new Error(`${outputName} already exists`);
  const release = await readJson(join(directory, 'release-manifest.json'));
  if (release?.product !== 'cxszn_menv' || !isWindowsReleaseVersion(release.version)
    || release.prerelease !== true || release.signed !== false || release.zip_verified !== true) {
    throw new Error('Expected the preview release manifest from New-PreviewRelease.ps1');
  }
  const assets = assetEntries(release, true);
  await checkAssets(directory, names, assets);
  const key = await findKey(developmentKeyId);
  const now = Date.now();
  const expires = Math.min(now + 90 * 24 * 60 * 60 * 1000, Date.parse(key.not_after));
  if (!(now < expires && Date.parse(key.not_before) <= now)) throw new Error('Signing key outside its validity window');
  const manifest = {
    ...fields,
    version: release.version,
    generated_at: new Date(now).toISOString(),
    expires_at: new Date(expires).toISOString(),
    signature: null,
    assets,
  };
  const payload = Buffer.from(stableStringify(manifest));
  const signature = sign(null, payload, await readFile(join(catalogRoot, 'private/runtime-root-dev.pem')));
  manifest.signature = { algorithm: key.algorithm, key_id: key.key_id, value: signature.toString('base64url') };
  checkSignature(manifest, key);
  await writeFile(output, JSON.stringify(manifest, null, 2) + '\n', { flag: 'wx' });
  console.log(`Signed ${outputName} for MEnv ${release.version} (Windows x64 EXE and ZIP).`);
}

async function verifyRelease(directory, names, output) {
  const manifest = await readJson(output);
  if (!isWindowsReleaseVersion(manifest?.version)
    || Object.keys(manifest).length !== Object.keys(fields).length + 5
    || Object.entries(fields).some(([name, value]) => manifest[name] !== value)) {
    throw new Error('Expected a Windows x64 preview manifest');
  }
  const signature = manifest.signature;
  if (signature?.algorithm !== 'ed25519' || Object.keys(signature).length !== 3
    || typeof signature.key_id !== 'string' || typeof signature.value !== 'string'
    || !/^[A-Za-z0-9_-]{86}$/.test(signature.value)) {
    throw new Error('Invalid update signature metadata');
  }
  const key = await findKey(signature.key_id);
  checkWindow(manifest, key, Date.now());
  checkSignature(manifest, key);
  await checkAssets(directory, names, assetEntries(manifest));
  console.log(`Verified ${outputName} and both MEnv ${manifest.version} assets.`);
}

try {
  const [mode, directory, ...extra] = process.argv.slice(2);
  if (!directory || extra.length || !['--sign', '--verify'].includes(mode)) {
    throw new Error('Usage: node scripts/catalog/sign-client-update.mjs --sign|--verify <release-directory>');
  }
  const releaseDirectory = resolve(directory);
  if (!(await lstat(releaseDirectory)).isDirectory()) throw new Error('Expected a release directory');
  const names = await readdir(releaseDirectory);
  const output = join(releaseDirectory, outputName);
  await (mode === '--sign' ? signRelease : verifyRelease)(releaseDirectory, names, output);
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
