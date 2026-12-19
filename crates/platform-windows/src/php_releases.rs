//! The PHP Windows release index supplies display metadata only.

use crate::{embedded_php_catalog, list_php_artifacts, PhpArtifactSummary, PhpCatalogDocument};
use cxszn_menv_ports::PortError;
use serde::Serialize;
use serde_json::{Map, Value};
use std::cmp::Reverse;
use std::time::Duration;

const RELEASE_INDEX_URL: &str = "https://downloads.php.net/~windows/releases/releases.json";
const MAX_RELEASE_INDEX_BYTES: usize = 512 * 1024;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhpCatalogListEntry {
    #[serde(flatten)]
    pub artifact: PhpArtifactSummary,
    pub available: bool,
    pub official_only: bool,
}

pub async fn refresh_php_catalog() -> Result<Vec<PhpCatalogListEntry>, PortError> {
    let catalog = embedded_php_catalog().map_err(|error| PortError::Platform(error.to_string()))?;
    let mut response = reqwest::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(release_request_error)?
        .get(RELEASE_INDEX_URL)
        .header(reqwest::header::CACHE_CONTROL, "no-cache")
        .send()
        .await
        .map_err(release_request_error)?;
    if !response.status().is_success() {
        return Err(PortError::Platform(format!(
            "PHP 官网发布索引返回 HTTP {}",
            response.status().as_u16()
        )));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(release_request_error)? {
        if chunk.len() > MAX_RELEASE_INDEX_BYTES - body.len() {
            return Err(PortError::Platform("PHP 官网发布索引超过大小限制".into()));
        }
        body.extend_from_slice(&chunk);
    }
    merge_php_releases(&catalog, &body)
}

fn release_request_error(error: reqwest::Error) -> PortError {
    PortError::Platform(
        if error.is_timeout() {
            "读取 PHP 官网发布索引超时"
        } else {
            "无法连接或读取 PHP 官网发布索引"
        }
        .into(),
    )
}

fn merge_php_releases(
    catalog: &PhpCatalogDocument,
    body: &[u8],
) -> Result<Vec<PhpCatalogListEntry>, PortError> {
    let index: Map<String, Value> = serde_json::from_slice(body)
        .map_err(|_| PortError::Platform("PHP 官网发布索引格式无效".into()))?;
    let mut official = index
        .iter()
        .filter_map(|(branch, release)| official_release(branch, release))
        .peekable();
    if official.peek().is_none() {
        return Err(PortError::Platform(
            "PHP 官网发布索引没有可识别的 Windows x64 NTS 正式版本".into(),
        ));
    }
    let mut entries: Vec<_> = list_php_artifacts(catalog)
        .map_err(|error| PortError::Platform(error.to_string()))?
        .into_iter()
        .map(|artifact| PhpCatalogListEntry {
            artifact,
            available: true,
            official_only: false,
        })
        .collect();
    entries.extend(official.filter(|entry| {
        let version = &entry.artifact.version;
        // Keep signed and revoked variants under catalog policy.
        !catalog.artifacts.iter().any(|artifact| {
            artifact.platform == "windows"
                && artifact.arch == "x86_64"
                && artifact.thread_safety == "nts"
                && artifact.version == *version
        }) && !catalog
            .policy
            .revoked_artifact_ids
            .contains(&format!("php-{version}-nts-x64"))
    }));
    entries.sort_by_cached_key(|entry| Reverse(version_parts(&entry.artifact.version)));
    Ok(entries)
}

fn official_release(branch: &str, release: &Value) -> Option<PhpCatalogListEntry> {
    let version = release.get("version")?.as_str()?;
    let (major, minor, patch) = version_parts(version)?;
    if version != format!("{major}.{minor}.{patch}") || branch != format!("{major}.{minor}") {
        return None;
    }
    let file_name = release.as_object()?.iter().find_map(|(key, build)| {
        let compiler = key.strip_prefix("nts-")?.strip_suffix("-x64")?;
        let digits = compiler
            .strip_prefix("vc")
            .or_else(|| compiler.strip_prefix("vs"))?;
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let path = build.get("zip")?.get("path")?.as_str()?;
        (path == format!("php-{version}-nts-Win32-{compiler}-x64.zip")).then_some(path)
    })?;
    Some(PhpCatalogListEntry {
        artifact: PhpArtifactSummary {
            family: "php".into(),
            artifact_id: format!("php-official-{version}-nts-x64"),
            version: version.into(),
            architecture: "x86_64".into(),
            thread_safety: "nts".into(),
            lifecycle: "unknown".into(),
            legacy: false,
            archival: false,
            file_name: file_name.into(),
            size_bytes: 0,
            installed: false,
        },
        available: false,
        official_only: true,
    })
}

fn version_parts(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.split('.');
    let version = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{create_php_install_spec, CatalogError};
    use std::path::Path;

    #[test]
    fn merges_official_releases_as_display_only_and_preserves_signed_entries() {
        let mut catalog = embedded_php_catalog().unwrap();
        catalog
            .policy
            .revoked_artifact_ids
            .push("php-9.15.0-nts-x64".into());
        let index = br#"{
            "9.9": {"version":"9.9.55","nts-vs18-x64":{"zip":{"path":"php-9.9.55-nts-Win32-vs18-x64.zip"}}},
            "9.10": {"version":"9.10.0","nts-vs18-x64":{"zip":{"path":"php-9.10.0-nts-Win32-vs18-x64.zip"}}},
            "9.11": {"version":"9.11.0RC1","nts-vs18-x64":{"zip":{"path":"php-9.11.0RC1-nts-Win32-vs18-x64.zip"}}},
            "9.12": {"version":"9.12.0","ts-vs18-x64":{"zip":{"path":"php-9.12.0-Win32-vs18-x64.zip"}}},
            "9.13": {"version":"9.13.0","nts-vs18-x64":{"zip":{"path":"../php-9.13.0-nts-Win32-vs18-x64.zip"}}},
            "9.14": {"version":"9.14.0","nts-vs18-x86":{"zip":{"path":"php-9.14.0-nts-Win32-vs18-x86.zip"}}},
            "9.15": {"version":"9.15.0","nts-vs18-x64":{"zip":{"path":"php-9.15.0-nts-Win32-vs18-x64.zip"}}},
            "7.4": {"version":"7.4.33","nts-vc15-x64":{"zip":{"path":"php-7.4.33-nts-Win32-vc15-x64.zip"}}}
        }"#;
        let entries = merge_php_releases(&catalog, index).unwrap();
        let observed: Vec<_> = entries.iter().filter(|entry| entry.official_only).collect();
        assert_eq!(observed.len(), 2);
        assert_eq!(observed[0].artifact.version, "9.10.0");
        assert_eq!(observed[1].artifact.version, "9.9.55");
        assert!(observed.iter().all(|entry| !entry.available));
        assert!(matches!(
            create_php_install_spec(
                &catalog,
                &observed[0].artifact.artifact_id,
                Path::new(r"C:\menv")
            ),
            Err(CatalogError::ArtifactNotFound(_))
        ));
        let old: Vec<_> = entries
            .iter()
            .filter(|entry| entry.artifact.version == "7.4.33")
            .collect();
        assert_eq!(old.len(), 1);
        assert!(old[0].available);
        assert!(!old[0].official_only);
        assert!(old[0].artifact.legacy);
    }

    #[test]
    fn empty_or_unrecognized_index_fails_refresh() {
        let catalog = embedded_php_catalog().unwrap();
        for index in [b"{}".as_slice(), b"<!doctype html>", b"{\"8.6\":{}}"] {
            assert!(merge_php_releases(&catalog, index).is_err());
        }
    }
}
