import { strict as assert } from 'node:assert';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { checkCatalog, checkPhar } from './prepare-composer.mjs';

const catalog = JSON.parse(readFileSync(new URL('../../catalog/manifests/composer-official.json', import.meta.url)));
const clock = Date.parse(catalog.generated_at) + 1000;

test('Composer uses the signed, fixed release only within its approval window', () => {
  checkCatalog(catalog, clock);
  for (const change of [{ url: 'https://example.org/composer.phar' }, { version: '1.0.0' },
    { size_bytes: 1 }, { revoked: true }, { signature: null }, { sha256: '0'.repeat(64) }]) {
    assert.throws(() => checkCatalog({ ...catalog, ...change }, clock));
  }
  assert.throws(() => checkCatalog(catalog, Date.parse(catalog.expires_at)));
});

test('a bad PHAR fails even when its byte count matches', () => {
  assert.throws(() => checkPhar(catalog, Buffer.alloc(catalog.size_bytes)));
  assert.throws(() => checkPhar(catalog, Buffer.alloc(0)));
});
