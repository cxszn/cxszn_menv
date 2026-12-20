# Runtime catalog

`schema/runtime-catalog.schema.json` is the versioned metadata contract for
runtime artifacts. It intentionally describes a source host and a relative
artifact path rather than accepting an arbitrary URL. The application must
resolve the host against its signed allowlist before downloading anything.

`fixtures/php-manifest.fixture.json` is a metadata-only test fixture. It is
marked `fixture: true`, has a `null` signature, and uses `source.kind: fixture`
with `not_for_download: true`. It is never a download manifest and contains no
binary payload or signing material.

Production catalogs must be signed by the catalog trust root and must not be
copied from the fixture. They must include a non-null signature, an approved
official source, a SHA-256 digest, an artifact size, an architecture, and a
non-expired validity window. Keep private catalog material under
`catalog/private/`, which is intentionally ignored by version control.

`trust/runtime-root.json` is the checked-in Ed25519 public trust root and is
validated by `schema/runtime-trust-root.schema.json`. The accompanying
`manifests/php-windows-official.json` is a generated, signed metadata catalog
for the verified x64 NTS PHP artifacts. Its sources are fixed to
`downloads.php.net/~windows/releases/`; the catalog contains no binary payload.
Revision 3 adds 8.6.1, 8.5.14, 8.4.29, 8.3.38 and 8.2.37. The stable
ZIPs use the official `archives/` URLs so an upstream patch release can
rotate the latest-only links without breaking existing plans. The catalog
also retains 8.2.34, 8.3.35, 8.4.26, 8.5.11 and the three legacy releases.
Desktop refresh reads the official Windows `releases.json` index for discovery
only. An unsigned entry cannot produce a download plan. PHP 5.6 and
older 7.x builds remain unavailable until an official, verifiable x64 artifact
can be added.
Run `pnpm catalog:verify` to verify the signature and print safe, non-writing
download plans. Run `pnpm catalog:generate` only when refreshing the catalog;
the development private key remains in the ignored `catalog/private/` folder.

The catalog verifier remains fail-closed: signature, key, expiry, revocation,
hash, size, source-host, archive-path, or platform checks must reject the
artifact rather than downgrade it to an unverified download.

## Composer build input

The standalone signed manifest `manifests/composer-official.json` pins one
[Composer release](https://getcomposer.org/download/). Its signed fields include
the fixed HTTPS URL, length, SHA-256, official release signature, Windows target,
minimum versions, validity window and revocation status. The Ed25519 envelope
uses the same development trust root and canonical JSON as the PHP catalog.
The original PHAR is also verified against the [upstream tags key](https://composer.github.io/pubkeys.html).

Run `node scripts/catalog/prepare-composer.mjs` to fetch the missing build input,
or add `--verify` for an offline check. The cache is ignored by Git. Updating the
pin requires a reviewed release and newly signed metadata. Keep signing material
outside version control. Never replace the PHAR manually inside an existing package.

## Windows PHP extensions

The signed `manifests/php-extensions-official.json` catalog is independent of
the PHP runtime ZIP catalog. Its x64 builds match the PHP branch, thread mode,
compiler and extension API. The Imagick 3.8.1 entries cover Windows PHP 8.3,
8.4 and 8.5 in TS and NTS builds. Each entry pins the ZIP and its 170 package
files. Installation places 27 `CORE_RL_*.dll` files next to the selected
`php.exe` and the other 143 files, including the extension DLL, format modules
and licenses, under `ext\menv-imagick`. A separate ownership record is stored
in that directory. Conflicts abort the operation and preserve existing files.
Other supported extensions extract the selected DLL only. Memcached does not
have a one-click installation entry.

Catalog expiry blocks new extension file operations. Verification of installed
Imagick files at launch still uses the bundled signed metadata. See
[ADR-0029](../tasks/ADR-0029-php-extension-management.md) for ownership and
upgrade rules.

When a release update is authorized, review the official Windows ZIPs and their
dependency imports first. Run `node scripts/catalog/generate-php-extensions.mjs --sign <reviewed-zip-directory>`
on the maintainer's Windows machine with the existing development signing key.
It rechecks the ZIP bytes at the fixed PHP origin. Revalidate both the catalog
and isolated DLL loading before shipping. Do not commit archives or private keys.
