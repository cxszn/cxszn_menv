//! MEnv's signed Windows release channel. Never accept a URL or install path from the UI.
mod files;
mod github;

use crate::catalog::{verify_catalog_signature, CatalogUse, PhpCatalogSignature};
use cxszn_menv_ports::PortError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use time::OffsetDateTime;

const MAX_ASSET_BYTES: u64 = 128 * 1024 * 1024;
const CURRENT: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Asset {
    file_name: String,
    size_bytes: u64,
    sha256: String,
}

fn file_name(version: &str, installer: bool) -> String {
    let suffix = if installer {
        "x64-setup.exe"
    } else {
        "windows-x64.zip"
    };
    format!("cxszn_menv_{version}_{suffix}")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: String,
    catalog_id: String,
    repository: String,
    platform: String,
    arch: String,
    prerelease: bool,
    min_app_version: String,
    revoked: bool,
    version: String,
    generated_at: String,
    expires_at: String,
    signature: PhpCatalogSignature,
    assets: [Asset; 2],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientUpdateInfo {
    current_version: String,
    version: String,
    prerelease: bool,
    notes: String,
    status: &'static str,
    package_kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    file_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
}

/// Kept on the native side. The webview only refers to an issued plan ID.
#[derive(Clone)]
pub struct ClientUpdatePlan {
    version: String,
    installer: bool,
    prerelease: bool,
    manifest: Vec<u8>,
}

fn invalid() -> PortError {
    PortError::Platform("MEnv 更新清单未通过校验，请重新检查更新。".into())
}

impl ClientUpdatePlan {
    fn verified_asset(&self) -> Result<Asset, PortError> {
        let raw = serde_json::from_slice(&self.manifest).map_err(|_| invalid())?;
        let doc: Manifest = serde_json::from_slice(&self.manifest).map_err(|_| invalid())?;
        if doc.schema_version != "1"
            || doc.catalog_id != "menv-windows-update"
            || doc.repository != "cxszn/cxszn_menv"
            || doc.platform != "windows"
            || doc.arch != "x86_64"
            || doc.revoked
            || doc.version != self.version
            || doc.prerelease != self.prerelease
            || github::version_key(&doc.min_app_version).is_none()
            || github::version_key(&doc.version).is_none()
        {
            return Err(invalid());
        }
        verify_catalog_signature(
            &raw,
            Some(&doc.signature),
            &doc.generated_at,
            &doc.expires_at,
            &doc.min_app_version,
            CatalogUse::NewOperation(OffsetDateTime::now_utc()),
        )
        .map_err(|_| invalid())?;
        for installer in [true, false] {
            if !doc.assets.iter().any(|a| {
                a.file_name == file_name(&self.version, installer)
                    && (1..=MAX_ASSET_BYTES).contains(&a.size_bytes)
                    && a.sha256.len() == 64
                    && a.sha256
                        .bytes()
                        .all(|v| v.is_ascii_hexdigit() && !v.is_ascii_uppercase())
            }) {
                return Err(invalid());
            }
        }
        doc.assets
            .into_iter()
            .find(|a| a.file_name == file_name(&self.version, self.installer))
            .ok_or_else(invalid)
    }

    pub fn version(&self) -> &str {
        &self.version
    }

    pub fn download(
        &self,
        root: &Path,
        cancel: &AtomicBool,
        mut progress: impl FnMut(u64),
    ) -> Result<PathBuf, PortError> {
        let asset = self.verified_asset()?;
        let _lock = crate::lock::acquire_named(
            r"Local\cxszn-menv-client-download",
            std::time::Duration::ZERO,
        )
        .map_err(|_| PortError::Platform("另一个 MEnv 窗口正在更新，请稍后再试。".into()))?;
        let check_cancel = || {
            if cancel.load(Ordering::Acquire) {
                Err(PortError::Platform("OPERATION_CANCELLED".into()))
            } else {
                Ok(())
            }
        };
        check_cancel()?;
        if let Some(path) = files::cached(root, &self.version, &asset)? {
            progress(asset.size_bytes);
            return Ok(path);
        }
        let bytes = github::download(
            &self.version,
            &asset.file_name,
            asset.size_bytes,
            cancel,
            &mut progress,
        )?;
        check_cancel()?;
        files::save(root, &self.version, &asset, &bytes)
    }

    pub fn open(&self, root: &Path, install: bool) -> Result<(), PortError> {
        let asset = self.verified_asset()?;
        if install && (!self.installer || !files::installed_client()?) {
            return Err(PortError::Platform(
                "当前程序不是安装版，请打开下载文件夹。".into(),
            ));
        }
        files::open(root, &self.version, &asset, install)
    }
}

pub fn check() -> Result<(ClientUpdateInfo, Option<ClientUpdatePlan>), PortError> {
    inspect(
        CURRENT,
        github::latest()?,
        files::installed_client()?,
        github::manifest,
    )
}

fn inspect(
    current: &str,
    latest: github::Release,
    installer: bool,
    load: impl FnOnce(&str) -> Result<Vec<u8>, PortError>,
) -> Result<(ClientUpdateInfo, Option<ClientUpdatePlan>), PortError> {
    let mut info = ClientUpdateInfo {
        current_version: current.into(),
        version: current.into(),
        prerelease: latest.prerelease,
        notes: String::new(),
        status: "current",
        package_kind: if installer { "installer" } else { "zip" },
        reason: None,
        plan_id: None,
        file_name: None,
        size_bytes: None,
        sha256: None,
    };
    if github::version_key(&latest.version).ok_or_else(invalid)?
        <= github::version_key(current).ok_or_else(invalid)?
    {
        return Ok((info, None));
    }
    info.version.clone_from(&latest.version);
    info.notes = latest.notes;
    info.status = "unavailable";
    let Some((_, size)) = latest
        .assets
        .iter()
        .find(|(name, _)| name == "menv-update.json")
    else {
        info.reason = Some("此版本尚未提供更新签名清单，暂时无法在线下载。");
        return Ok((info, None));
    };
    if !(1..=65536).contains(size) {
        info.reason = Some("更新签名清单大小异常，已阻止下载。");
        return Ok((info, None));
    }
    let manifest = load(&latest.version)?;
    let plan = ClientUpdatePlan {
        version: latest.version,
        installer,
        prerelease: latest.prerelease,
        manifest,
    };
    let Ok(asset) = plan.verified_asset() else {
        info.reason = Some("签名清单无效、已过期或与此版本不匹配，已阻止下载。");
        return Ok((info, None));
    };
    if plan.manifest.len() as u64 != *size
        || !latest
            .assets
            .iter()
            .any(|(name, size)| name == &asset.file_name && *size == asset.size_bytes)
    {
        info.reason = Some("GitHub 上的 Windows x64 更新包缺失或大小不符，已阻止下载。");
        return Ok((info, None));
    }
    info.status = "available";
    info.file_name = Some(asset.file_name);
    info.size_bytes = Some(asset.size_bytes);
    info.sha256 = Some(asset.sha256);
    Ok((info, Some(plan)))
}

#[cfg(test)]
mod tests;
