import { strict as assert } from 'node:assert';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, rmdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const script = fileURLToPath(new URL('./sign-client-update.mjs', import.meta.url));
const signaturePath = 'menv-update.json';
const rmTestFile = (path) => rmSync(path, { force: true });

function run(mode, directory, expectedError) {
  const result = spawnSync(process.execPath, [script, mode, directory], { encoding: 'utf8' });
  assert.equal(result.status, 1, result.error?.message ?? result.stdout);
  assert.match(result.stderr, expectedError);
}

function fixture(context) {
  const directory = mkdtempSync(join(tmpdir(), 'menv-update-'));
  const assets = ['cxszn_menv_0.0.4_x64-setup.exe', 'cxszn_menv_0.0.4_windows-x64.zip'].map((name) => {
    const bytes = Buffer.from(name);
    const path = join(directory, name);
    writeFileSync(path, bytes);
    context.after(() => rmTestFile(path));
    return { name, size_bytes: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex').toUpperCase() };
  });
  context.after(() => rmTestFile(join(directory, 'release-manifest.json')));
  context.after(() => rmTestFile(join(directory, signaturePath)));
  context.after(() => rmdirSync(directory));
  return { directory, assets };
}

test('sign rejects unsafe metadata and mismatched assets before writing an update manifest', (context) => {
  const { directory, assets } = fixture(context);
  const manifest = { product: 'cxszn_menv', version: '0.0.4', prerelease: true, signed: false, zip_verified: true, assets };
  for (const [change, error] of [
    [{ prerelease: false }, /preview release manifest/],
    [{ zip_verified: false }, /preview release manifest/],
    [{ version: 'v0.0.4' }, /preview release manifest/],
    [{ version: '4294967296.0.4' }, /preview release manifest/],
    [{ version: '0.4294967296.4' }, /preview release manifest/],
    [{ version: '0.0.4294967296' }, /preview release manifest/],
    [{ version: '0.0.4294967295' }, /asset entries/],
    [{ assets: [{ ...assets[0], name: '../cxszn_menv_0.0.4_x64-setup.exe' }, assets[1]] }, /asset entries/],
    [{ assets: [assets[0], assets[0]] }, /asset entries/],
    [{ assets: [{ ...assets[0], size_bytes: 134217729 }, assets[1]] }, /asset entries/],
    [{ assets: [{ ...assets[0], size_bytes: 134217728 }, assets[1]] }, /size mismatch/],
    [{ assets: [{ ...assets[0], size_bytes: assets[0].size_bytes + 1 }, assets[1]] }, /size mismatch/],
    [{ assets: [{ ...assets[0], sha256: '0'.repeat(64) }, assets[1]] }, /SHA-256 mismatch/],
  ]) {
    writeFileSync(join(directory, 'release-manifest.json'), JSON.stringify({ ...manifest, ...change }));
    run('--sign', directory, error);
    assert.equal(existsSync(join(directory, signaturePath)), false);
  }
});

test('sign refuses to accept unexpected file spelling or an existing output', (context) => {
  const { directory, assets } = fixture(context);
  writeFileSync(join(directory, 'release-manifest.json'), JSON.stringify({
    product: 'cxszn_menv', version: '0.0.4', prerelease: true, signed: false, zip_verified: true, assets,
  }));
  const path = join(directory, assets[0].name);
  rmTestFile(path);
  const upper = join(directory, assets[0].name.toUpperCase());
  writeFileSync(upper, 'fixture');
  try {
    run('--sign', directory, /missing release asset/);
  } finally {
    rmTestFile(upper);
  }
  const output = join(directory, signaturePath);
  mkdirSync(output);
  try {
    run('--sign', directory, /menv-update.json already exists/);
  } finally {
    rmdirSync(output);
  }
});

test('verify rejects malformed or out-of-window manifests and checks the Ed25519 signature', (context) => {
  const { directory, assets } = fixture(context);
  const manifest = {
    schema_version: '1', catalog_id: 'menv-windows-update', repository: 'cxszn/cxszn_menv', version: '0.0.4',
    platform: 'windows', arch: 'x86_64', prerelease: true, min_app_version: '0.0.3', revoked: false,
    signature: { algorithm: 'ed25519', key_id: 'cxszn-menv-runtime-dev-2026', value: 'A'.repeat(86) },
    generated_at: '2026-10-12T00:00:00.000Z', expires_at: '2027-10-12T00:00:00.000Z',
    assets: assets.map(({ name, sha256, size_bytes }) => ({ file_name: name, size_bytes, sha256: sha256.toLowerCase() })),
  };
  for (const [change, error] of [
    [{ revoked: true }, /Windows x64 preview manifest/],
    [{ version: '0.0.4294967296' }, /Windows x64 preview manifest/],
    [{ signature: { ...manifest.signature, value: 'A' } }, /signature metadata/],
    [{ signature: { ...manifest.signature, key_id: 'untrusted' } }, /trusted signing key/],
    [{ expires_at: '2026-10-12T00:00:00.000Z' }, /validity window/],
    [{ generated_at: '2027-10-12T00:00:00.000Z' }, /validity window/],
    [{ expires_at: '2027-10-13T00:00:00.000Z' }, /validity window/],
    [{ generated_at: '2026-10-12' }, /validity window/],
  ]) {
    writeFileSync(join(directory, signaturePath), JSON.stringify({ ...manifest, ...change }));
    run('--verify', directory, error);
  }
  writeFileSync(join(directory, signaturePath), JSON.stringify(manifest));
  // This signature is deliberately invalid. An expired development key also fails closed.
  run('--verify', directory, /signature verification failed|validity window/);
});
