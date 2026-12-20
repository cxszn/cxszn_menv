//! Port traits used by the application layer.
//!
//! Implementations live in platform-specific crates.  Keeping these traits
//! free from Tauri and Windows types lets CLI, MCP, and desktop share behavior.

use cxszn_menv_domain::{
    EnvironmentSnapshot, PhpExtensionAction, PhpExtensionBinding, PhpFileChange, PhpIniProject,
    PhpSite, PhpUpgradeBinding, RuntimeFamily, RuntimeId, RuntimeRecord,
};
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanRequest {
    pub family: Option<RuntimeFamily>,
    pub include_common_locations: bool,
}

impl Default for ScanRequest {
    fn default() -> Self {
        Self {
            family: None,
            include_common_locations: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifyPathRequest {
    pub family: RuntimeFamily,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Error, PartialEq, Eq)]
pub enum PortError {
    #[error("operation is not supported on this platform")]
    UnsupportedPlatform,
    #[error("path is invalid: {0}")]
    InvalidPath(String),
    #[error("runtime executable did not respond in time")]
    ProbeTimeout,
    #[error("该版本出现新的 PHP 进程，请重新确认卸载范围。")]
    PhpProcessesChanged,
    #[error("端口 {0} 已被占用，请更换端口。")]
    PhpServerPortInUse(u16),
    #[error("同一 PHP 和网站根目录已在运行：{label}。请打开已有网站或选择另开端口。")]
    PhpSiteAlreadyRunning { server_id: String, label: String },
    #[error("网站记录不存在，请刷新网站列表。")]
    PhpSiteNotFound,
    #[error("网站绑定的 PHP 不可用或版本已变更，请在环境管理中重新扫描，再编辑网站选择 PHP。")]
    PhpSiteBindingUnavailable,
    #[error("该本地服务已停止，请重新启动。")]
    PhpServerNotRunning,
    #[error("platform operation failed: {0}")]
    Platform(String),
    #[error("backup was not completed; a file was retained for recovery at {backup_path}")]
    BackupRecoveryRequired { backup_path: String },
    #[error("php.ini was not fully saved; check the retained file at {path}")]
    IniRecoveryRequired { path: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IniBackupArtifact {
    pub path: PathBuf,
    pub sha256: String,
}

/// An app-owned, create-new backup store. Creation must flush and read back
/// the artifact; errors after creation retain it rather than deleting by name.
/// Source files and pre-existing backup files must never be overwritten.
pub trait PhpIniBackupStore: Send + Sync {
    fn source_path(
        &self,
        _executable: &Path,
        detected: Option<&str>,
    ) -> Result<Option<PathBuf>, PortError> {
        Ok(detected.map(PathBuf::from))
    }

    fn read_source(&self, path: &Path) -> Result<Vec<u8>, PortError>;
    fn create_backup(
        &self,
        backup_id: &str,
        contents: &[u8],
    ) -> Result<IniBackupArtifact, PortError>;
    fn get_backup(&self, backup_id: &str) -> Result<IniBackupArtifact, PortError>;
}

pub trait PhpIniStore: PhpIniBackupStore {
    fn project(&self) -> Option<&PhpIniProject> {
        None
    }
    /// Return the reviewed source path and the initialized text that would be published.
    fn template(&self, _executable: &Path) -> Result<Option<(PathBuf, String)>, PortError> {
        Ok(None)
    }
    fn target_path(&self, executable: &Path) -> Result<PathBuf, PortError>;
    fn legacy_path(&self, _executable: &Path) -> Result<Option<PathBuf>, PortError> {
        Ok(None)
    }
    /// Preserve the reviewed legacy file under a new name, without replacing another backup.
    fn retire_legacy(
        &self,
        _executable: &Path,
        _plan_id: &str,
        _expected: &[u8],
    ) -> Result<(), PortError> {
        Err(PortError::UnsupportedPlatform)
    }
    fn exists(&self, path: &Path) -> Result<bool, PortError>;
    fn extensions(&self, directory: &Path) -> Result<Vec<String>, PortError>;
    fn publish(
        &self,
        executable: &Path,
        plan_id: &str,
        expected: Option<&[u8]>,
        content: &[u8],
    ) -> Result<(), PortError>;
}

/// Resolve signed artifacts and owned files locally. Recheck the binding before publication,
/// call commit only after verification, and restore the prior files if commit fails.
pub trait PhpExtensionStore: Send + Sync {
    fn has_install_journal(&self, _runtime: &RuntimeRecord) -> Result<bool, PortError> {
        Ok(false)
    }
    fn inspect(
        &self,
        runtime: &RuntimeRecord,
        sites: &[PhpSite],
        action: PhpExtensionAction,
        artifact_id: &str,
    ) -> Result<PhpExtensionBinding, PortError>;
    fn apply(
        &self,
        runtime: &RuntimeRecord,
        sites: &[PhpSite],
        binding: &PhpExtensionBinding,
        plan_id: &str,
        commit: &mut dyn FnMut() -> Result<(), PortError>,
    ) -> Result<(), PortError>;
}

pub trait PhpUpgradeStore: Send + Sync {
    fn has_install_journal(&self, _runtime: &RuntimeRecord) -> Result<bool, PortError> {
        Ok(false)
    }
    fn inspect(
        &self,
        source: &RuntimeRecord,
        artifact_id: Option<&str>,
        target: Option<&RuntimeRecord>,
    ) -> Result<PhpUpgradeBinding, PortError>;
    fn apply(
        &self,
        source: &RuntimeRecord,
        target: Option<&RuntimeRecord>,
        binding: &PhpUpgradeBinding,
        plan_id: &str,
        commit: &mut dyn FnMut(RuntimeRecord) -> Result<(), PortError>,
    ) -> Result<(), PortError>;
}

/// Only the platform adapter can resolve the two supported managed PHP layouts.
pub trait PhpFileStore: Send + Sync {
    fn inspect_manual(
        &self,
        executable: &Path,
        version: &str,
        removal: cxszn_menv_domain::ManualPhpRemoval,
        backup_ids: &[String],
    ) -> Result<PhpFileChange, PortError>;

    fn inspect(
        &self,
        executable: &Path,
        version: &str,
        migrate: bool,
        backup_ids: &[String],
    ) -> Result<PhpFileChange, PortError>;
    fn apply(
        &self,
        change: &PhpFileChange,
        plan_id: &str,
        commit: &mut dyn FnMut() -> Result<(), PortError>,
    ) -> Result<(), PortError>;
    fn finish(&self, change: &PhpFileChange, plan_id: &str) -> Result<(), PortError>;
}

/// Discovers runtimes without mutating PATH or taking ownership of them.
pub trait RuntimeProvider: Send + Sync {
    fn family(&self) -> RuntimeFamily;

    fn scan(&self, request: &ScanRequest) -> Result<Vec<RuntimeRecord>, PortError>;

    fn verify_path(&self, request: &VerifyPathRequest) -> Result<RuntimeRecord, PortError>;
}

/// Read/write boundary for the persisted environment snapshot. Implementations
/// must use a journal for mutations; this trait does not expose arbitrary SQL.
pub trait EnvironmentStore: Send + Sync {
    fn load(&self) -> Result<EnvironmentSnapshot, PortError>;

    fn save(&self, snapshot: &EnvironmentSnapshot) -> Result<(), PortError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmationRecord {
    pub token_hash: String,
    pub plan_id: String,
    pub plan_hash: String,
    pub actor: String,
    pub expires_at_epoch_seconds: u64,
}

/// Records only token digests issued by the trusted host confirmation surface.
/// Inserts are atomic/create-new; lookup never creates an approval record.
pub trait ConfirmationStore: Send + Sync {
    fn insert(&self, record: &ConfirmationRecord) -> Result<(), PortError>;
    fn find(&self, token_hash: &str) -> Result<Option<ConfirmationRecord>, PortError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathLease {
    pub lease_id: String,
    pub shim_directory: PathBuf,
    /// The already-verified runtime executable that the app-owned shim must
    /// target. `None` is allowed only for contract fakes that manage PATH
    /// without publishing a runtime shim.
    pub target_executable: Option<PathBuf>,
}

/// User-level PATH lease adapter. It must preserve unknown entries and reject
/// concurrent external modifications rather than overwriting them.
pub trait UserPathStore: Send + Sync {
    fn read(&self) -> Result<Vec<String>, PortError>;

    fn apply_lease(&self, lease: &PathLease) -> Result<(), PortError>;

    fn remove_lease(&self, lease: &PathLease) -> Result<(), PortError>;

    /// Keep rollback files until the caller commits the verified PATH and environment.
    fn sync_php_commands(
        &self,
        _shim_directory: &Path,
        _before: &std::collections::BTreeMap<String, PathBuf>,
        _after: &std::collections::BTreeMap<String, PathBuf>,
        _migration_plan: Option<&str>,
        _commit: &mut dyn FnMut(Vec<String>) -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        Err(PortError::UnsupportedPlatform)
    }
}

/// Process probing is explicit and bounded. Shell command strings are not part
/// of this interface; adapters receive an executable and argv separately.
pub trait ProcessProbe: Send + Sync {
    fn run_version_probe(&self, executable: &Path, args: &[String]) -> Result<String, PortError>;
}

/// Minimal in-memory store for contract tests and the Tauri shell skeleton.
#[derive(Default)]
pub struct EmptyEnvironmentStore;

impl EnvironmentStore for EmptyEnvironmentStore {
    fn load(&self) -> Result<EnvironmentSnapshot, PortError> {
        Ok(EnvironmentSnapshot::default())
    }

    fn save(&self, _snapshot: &EnvironmentSnapshot) -> Result<(), PortError> {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeLookup {
    pub id: RuntimeId,
    pub family: RuntimeFamily,
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoopProvider;

    impl RuntimeProvider for NoopProvider {
        fn family(&self) -> RuntimeFamily {
            RuntimeFamily::Php
        }

        fn scan(&self, _request: &ScanRequest) -> Result<Vec<RuntimeRecord>, PortError> {
            Ok(Vec::new())
        }

        fn verify_path(&self, _request: &VerifyPathRequest) -> Result<RuntimeRecord, PortError> {
            Err(PortError::UnsupportedPlatform)
        }
    }

    #[test]
    fn provider_contract_is_read_only() {
        let provider = NoopProvider;
        let records = provider
            .scan(&ScanRequest::default())
            .expect("scan succeeds");
        assert!(records.is_empty());
        assert_eq!(provider.family(), RuntimeFamily::Php);
    }
}
