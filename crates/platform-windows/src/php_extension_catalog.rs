//! Signed PECL metadata is the only authority for network requests and DLL bytes.
use crate::catalog::{
    is_full_php_version, verify_catalog_signature, CatalogUse, PhpCatalogSignature,
};
use cxszn_menv_ports::PortError;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::time::Duration;

const CATALOG: &str = include_str!("../../../catalog/manifests/php-extensions-official.json");

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PhpExtensionArtifact {
    pub artifact_id: String,
    pub name: String,
    pub version: String,
    pub php_version: String,
    pub thread_safety: String,
    pub arch: String,
    pub compiler: String,
    pub extension_build: String,
    pub zend_extension: bool,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub dll_name: String,
    pub dll_size_bytes: u64,
    pub dll_sha256: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_files: Vec<RuntimeFile>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuntimeFile {
    pub name: String,
    pub size_bytes: u64,
    pub sha256: String,
}

impl PhpExtensionArtifact {
    pub fn matches(
        &self,
        php_version: &str,
        thread_safety: &str,
        arch: &str,
        compiler: &str,
    ) -> bool {
        (php_version == self.php_version
            || (is_full_php_version(php_version)
                && php_version
                    .rsplit_once('.')
                    .is_some_and(|(branch, _)| branch == self.php_version)))
            && self.thread_safety.eq_ignore_ascii_case(thread_safety)
            && (arch.eq_ignore_ascii_case("x64") || arch.eq_ignore_ascii_case(&self.arch))
            && self.compiler.eq_ignore_ascii_case(compiler)
    }
}

pub fn compare_extension_versions(left: &str, right: &str) -> Ordering {
    fn parts(value: &str) -> impl Iterator<Item = Option<u64>> + '_ {
        value.split('.').map(|part| part.parse().ok())
    }
    parts(left).cmp(parts(right))
}

pub fn list_php_extensions() -> Result<Vec<PhpExtensionArtifact>, PortError> {
    parse_catalog(CATALOG)
}

// Only for launching an already installed bundle. All changes recheck the current catalog.
pub(crate) fn pinned_imagick_files() -> Result<Vec<PhpExtensionArtifact>, PortError> {
    let mut pins = parse_for(CATALOG, CatalogUse::InstalledFiles)?;
    pins.retain(|entry| entry.name == "imagick");
    Ok(pins)
}

pub fn download_php_extension(artifact: &PhpExtensionArtifact) -> Result<Vec<u8>, PortError> {
    if artifact.name == "imagick" {
        return Err(invalid_catalog());
    }
    verified_dll(artifact, &download_archive(artifact)?)
}

pub(crate) fn download_imagick_bundle(
    artifact: &PhpExtensionArtifact,
) -> Result<Vec<(String, Vec<u8>)>, PortError> {
    if artifact.name != "imagick" {
        return Err(invalid_catalog());
    }
    verified_bundle(artifact, &download_archive(artifact)?)
}

fn download_archive(artifact: &PhpExtensionArtifact) -> Result<Vec<u8>, PortError> {
    if !list_php_extensions()?.contains(artifact) {
        return Err(PortError::Platform(
            "扩展包不在当前有效的签名清单中。".into(),
        ));
    }
    let failed = || PortError::Platform("无法下载 PHP 扩展包，请检查网络并重试。".into());
    let response = reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .and_then(|client| client.get(&artifact.url).send())
        .map_err(|_| failed())?;
    if response.status() != reqwest::StatusCode::OK
        || response.content_length() != Some(artifact.size_bytes)
    {
        return Err(failed());
    }
    let mut bytes = Vec::with_capacity(artifact.size_bytes as usize);
    response
        .take(artifact.size_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| failed())?;
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtensionPolicy {
    min_app_version: String,
    revoked_artifact_ids: Vec<String>,
    min_versions: HashMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtensionCatalog {
    schema_version: String,
    catalog_id: String,
    catalog_revision: u64,
    platform: String,
    generated_at: String,
    expires_at: String,
    signature: PhpCatalogSignature,
    policy: ExtensionPolicy,
    artifacts: Vec<PhpExtensionArtifact>,
}

fn invalid_catalog() -> PortError {
    PortError::Platform("PHP 扩展清单格式、来源或构建信息不符合要求。".into())
}

fn parse_catalog(json: &str) -> Result<Vec<PhpExtensionArtifact>, PortError> {
    parse_for(
        json,
        CatalogUse::NewOperation(time::OffsetDateTime::now_utc()),
    )
}

fn parse_for(json: &str, usage: CatalogUse) -> Result<Vec<PhpExtensionArtifact>, PortError> {
    let raw: serde_json::Value = serde_json::from_str(json).map_err(|_| invalid_catalog())?;
    let doc: ExtensionCatalog =
        serde_json::from_value(raw.clone()).map_err(|_| invalid_catalog())?;
    verify_catalog_signature(
        &raw,
        Some(&doc.signature),
        &doc.generated_at,
        &doc.expires_at,
        &doc.policy.min_app_version,
        usage,
    )
    .map_err(|error| PortError::Platform(format!("PHP 扩展清单校验失败。{error}")))?;
    doc.available()
}

impl ExtensionCatalog {
    fn available(mut self) -> Result<Vec<PhpExtensionArtifact>, PortError> {
        if self.schema_version != "1"
            || self.catalog_id != "php-extensions-official"
            || self.catalog_revision == 0
            || self.platform != "windows"
            || self.artifacts.is_empty()
        {
            return Err(invalid_catalog());
        }
        let mut ids = HashSet::new();
        for a in &self.artifacts {
            if !a.valid()
                || !ids.insert(&a.artifact_id)
                || !self
                    .policy
                    .min_versions
                    .get(&a.name)
                    .is_some_and(|s| is_full_php_version(s))
            {
                return Err(invalid_catalog());
            }
        }
        self.artifacts.retain(|a| {
            !self.policy.revoked_artifact_ids.contains(&a.artifact_id)
                && !compare_extension_versions(&a.version, &self.policy.min_versions[&a.name])
                    .is_lt()
        });
        self.artifacts.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| compare_extension_versions(&b.version, &a.version))
        });
        Ok(self.artifacts)
    }
}

impl PhpExtensionArtifact {
    fn valid(&self) -> bool {
        let (api, compiler) = match self.php_version.as_str() {
            "8.3" => ("20230831", "vs16"),
            "8.4" => ("20240924", "vs17"),
            "8.5" => ("20250925", "vs17"),
            _ => return false,
        };
        let name = &self.name;
        let version = &self.version;
        let id = format!(
            "php_{name}-{version}-{}-{}-{compiler}-x64",
            self.php_version, self.thread_safety
        );
        let max_zip_mb = if name == "imagick" {
            if version != "3.8.1" || !valid_imagick_runtime(&self.runtime_files) {
                return false;
            }
            32
        } else {
            if !self.runtime_files.is_empty() {
                return false;
            }
            8
        };
        matches!(
            name.as_str(),
            "apcu" | "igbinary" | "mongodb" | "redis" | "xdebug" | "yaml" | "imagick"
        ) && is_full_php_version(version)
            && self.arch == "x86_64"
            && matches!(self.thread_safety.as_str(), "nts" | "ts")
            && self.compiler == compiler
            && self.extension_build
                == format!(
                    "API{api},{},{}",
                    self.thread_safety.to_ascii_uppercase(),
                    compiler.to_ascii_uppercase()
                )
            && self.zend_extension == (name == "xdebug")
            && self.artifact_id == id
            && self.url
                == format!(
                    "https://downloads.php.net/~windows/pecl/releases/{name}/{version}/{id}.zip"
                )
            && self.dll_name == format!("php_{name}.dll")
            && (1..=max_zip_mb * 1024 * 1024).contains(&self.size_bytes)
            && (1..=4 * 1024 * 1024).contains(&self.dll_size_bytes)
            && valid_digest(&self.sha256)
            && valid_digest(&self.dll_sha256)
    }
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn valid_imagick_runtime(files: &[RuntimeFile]) -> bool {
    let mut names = HashSet::new();
    files.len() == 169
        && files.iter().all(|file| {
            let name = file.name.as_str();
            let allowed = matches!(
                name,
                "LICENSE" | "LICENSE.ImageMagick" | "FILTER_analyze_.dll"
            ) || name
                .strip_prefix("CORE_RL_")
                .or_else(|| name.strip_prefix("IM_MOD_RL_"))
                .and_then(|s| s.strip_suffix("_.dll"))
                .is_some_and(|s| {
                    !s.is_empty()
                        && s.len() <= 64
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
                });
            allowed
                && names.insert(name.to_ascii_lowercase())
                && (1..=8 * 1024 * 1024).contains(&file.size_bytes)
                && valid_digest(&file.sha256)
        })
        && [
            "LICENSE",
            "LICENSE.ImageMagick",
            "CORE_RL_MagickCore_.dll",
            "CORE_RL_MagickWand_.dll",
        ]
        .iter()
        .all(|required| files.iter().any(|f| f.name == *required))
        && files.iter().map(|f| f.size_bytes).sum::<u64>() <= 40 * 1024 * 1024
}

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn x64_dll(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"MZ") || bytes.len() < 64 {
        return false;
    }
    let pe = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
    let Some(header) = bytes.get(pe..pe + 26) else {
        return false;
    };
    header.starts_with(b"PE\0\0\x64\x86")
        && header[23] & 0x20 != 0
        && header[24..26] == 0x20bu16.to_le_bytes()
}

fn valid_dll_build(artifact: &PhpExtensionArtifact, bytes: &[u8]) -> bool {
    let has_build = |build: &str| bytes.split(|b| *b == 0).any(|s| s == build.as_bytes());
    x64_dll(bytes)
        && has_build(&artifact.extension_build)
        && (!artifact.zend_extension
            || has_build(&artifact.extension_build.replacen("API", "API4", 1)))
}

fn verified_dll(artifact: &PhpExtensionArtifact, bytes: &[u8]) -> Result<Vec<u8>, PortError> {
    if !artifact.runtime_files.is_empty() {
        return Err(invalid_catalog());
    }
    Ok(verified_bundle(artifact, bytes)?.remove(0).1)
}

fn verified_bundle(
    artifact: &PhpExtensionArtifact,
    bytes: &[u8],
) -> Result<Vec<(String, Vec<u8>)>, PortError> {
    let invalid = || PortError::Platform("扩展压缩包、DLL 摘要或 PHP 构建校验失败。".into());
    if bytes.len() as u64 != artifact.size_bytes
        || digest(bytes) != artifact.sha256
        || bytes.len() < 22
    {
        return Err(invalid());
    }
    // zip merges duplicate names. Require the original count from the comment-free PECL ZIP footer.
    let footer = &bytes[bytes.len() - 22..];
    let count = u16::from_le_bytes([footer[10], footer[11]]) as usize;
    let (max_entries, max_mb) = if artifact.name == "imagick" {
        (400, 128)
    } else {
        (64, 32)
    };
    if !footer.starts_with(b"PK\x05\x06") || !(1..=max_entries).contains(&count) {
        return Err(invalid());
    }
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    if archive.len() != count
        || archive.offset() != 0
        || !archive.comment().is_empty()
        || archive.has_overlapping_files().map_err(|_| invalid())?
    {
        return Err(invalid());
    }
    let mut total = 0u64;
    let mut names = HashSet::new();
    // These signed YAML builds have no direct or delay import of the bundled library.
    let mut ignored = match (
        artifact.name.as_str(),
        artifact.version.as_str(),
        artifact.php_version.as_str(),
    ) {
        ("yaml", "2.3.0", "8.4") => Some("libxml2.dll"),
        ("yaml", "2.3.0", "8.5") => Some("libzstd.dll"),
        _ => None,
    };
    for index in 0..count {
        let entry = archive.by_index_raw(index).map_err(|_| invalid())?;
        let name = entry.name();
        total = total.saturating_add(entry.size());
        if total > max_mb * 1024 * 1024
            || entry.is_symlink()
            || entry.encrypted()
            || !names.insert(name.to_ascii_lowercase())
            || name.trim_end_matches('/').split('/').any(|part| {
                part.is_empty()
                    || part.ends_with('.')
                    || !part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-+.".contains(&b))
            })
        {
            return Err(invalid());
        }
        if !name.to_ascii_lowercase().ends_with(".dll") {
            continue;
        }
        if ignored == Some(name) && entry.is_file() {
            ignored = None;
            continue;
        }
        if name != artifact.dll_name && !artifact.runtime_files.iter().any(|f| f.name == name) {
            return Err(invalid());
        }
    }
    if ignored.is_some() {
        return Err(invalid());
    }
    // Never publish a ZIP path. Read only exact names chosen by the verified manifest.
    let mut read = |name: &str, size: u64, expected: &str| {
        let entry = archive.by_name(name).map_err(|_| invalid())?;
        if !entry.is_file() || entry.size() != size {
            return Err(invalid());
        }
        let mut data = Vec::with_capacity(size as usize);
        entry
            .take(size + 1)
            .read_to_end(&mut data)
            .map_err(|_| invalid())?;
        if data.len() as u64 != size || digest(&data) != expected {
            return Err(invalid());
        }
        Ok(data)
    };
    let dll = read(
        &artifact.dll_name,
        artifact.dll_size_bytes,
        &artifact.dll_sha256,
    )?;
    if !valid_dll_build(artifact, &dll) {
        return Err(invalid());
    }
    let mut files = vec![(artifact.dll_name.clone(), dll)];
    for file in &artifact.runtime_files {
        let data = read(&file.name, file.size_bytes, &file.sha256)?;
        if file.name.ends_with(".dll") && !x64_dll(&data) {
            return Err(invalid());
        }
        files.push((file.name.clone(), data));
    }
    Ok(files)
}

#[cfg(test)]
mod tests;
