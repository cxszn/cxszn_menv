//! Filesystem adapter shared by the GUI editor and native backup commands.
pub(crate) use cxszn_menv_core::application::PhpIniBackupInfo;
use cxszn_menv_core::application::{ApplicationError, ChangePlan, ConfirmationToken, Orchestrator};
use cxszn_menv_core::ports::{
    EnvironmentStore, IniBackupArtifact, PhpIniBackupStore, PhpIniStore, PortError, UserPathStore,
};
use cxszn_menv_core::windows::php_ini::{
    ensure_no_reparse, extension_files, ini_hash, local_path, php_ini_path, publish_version_ini,
    read_ini, retire_legacy_ini, version_ini_path,
};
use std::io::Write;
use std::path::{Path, PathBuf};

const MAX_INI_BYTES: u64 = cxszn_menv_core::application::MAX_INI_BYTES as u64;

pub(crate) struct WindowsPhpIniBackupStore {
    pub(crate) data_root: PathBuf,
}

pub(crate) fn bind_backup_source<S: EnvironmentStore, P: UserPathStore>(
    service: &Orchestrator<S, P>,
    plan: &mut ChangePlan,
    data_root: &Path,
) -> Result<(), ApplicationError> {
    service.bind_php_ini_backup_source(
        plan,
        &WindowsPhpIniBackupStore {
            data_root: data_root.to_owned(),
        },
    )
}

/// Callers serialize native writes with the user-scoped operation mutex.
pub(crate) fn apply_confirmed_backup<S: EnvironmentStore, P: UserPathStore>(
    service: &Orchestrator<S, P>,
    plan: &ChangePlan,
    confirmation: Option<&ConfirmationToken>,
    data_root: &Path,
) -> Result<PhpIniBackupInfo, ApplicationError> {
    service.apply_php_ini_backup(
        plan,
        confirmation,
        &WindowsPhpIniBackupStore {
            data_root: data_root.to_owned(),
        },
    )
}

impl WindowsPhpIniBackupStore {
    fn backup_path(&self, backup_id: &str) -> Result<PathBuf, PortError> {
        uuid::Uuid::parse_str(backup_id)
            .map_err(|_| PortError::InvalidPath("backup id must be a UUID".into()))?;
        let root = local_path(&self.data_root)?;
        let path = PathBuf::from(root)
            .join("backups")
            .join("php-ini")
            .join(format!("{backup_id}.php.ini.bak"));
        ensure_no_reparse(&path, true)?;
        Ok(path)
    }
}

impl PhpIniBackupStore for WindowsPhpIniBackupStore {
    fn source_path(
        &self,
        executable: &Path,
        _detected: Option<&str>,
    ) -> Result<Option<PathBuf>, PortError> {
        let source = version_ini_path(executable)?;
        Ok(self.exists(&source)?.then_some(source))
    }

    fn read_source(&self, path: &Path) -> Result<Vec<u8>, PortError> {
        read_ini(path, MAX_INI_BYTES)
    }

    fn create_backup(
        &self,
        backup_id: &str,
        contents: &[u8],
    ) -> Result<IniBackupArtifact, PortError> {
        let path = self.backup_path(backup_id)?;
        let parent = path.parent().expect("validated backup path has a parent");
        std::fs::create_dir_all(parent)
            .map_err(|e| PortError::Platform(format!("create php.ini backup directory: {e}")))?;
        ensure_no_reparse(parent, false)?;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| PortError::Platform(format!("create php.ini backup: {e}")))?;
        let written = file.write_all(contents).and_then(|_| file.sync_all());
        drop(file);
        if written.is_err() {
            return Err(PortError::BackupRecoveryRequired {
                backup_path: path.to_string_lossy().into_owned(),
            });
        }
        self.get_backup(backup_id)
            .map_err(|_| PortError::BackupRecoveryRequired {
                backup_path: path.to_string_lossy().into_owned(),
            })
    }

    fn get_backup(&self, backup_id: &str) -> Result<IniBackupArtifact, PortError> {
        let path = self.backup_path(backup_id)?;
        let sha256 = ini_hash(&read_ini(&path, MAX_INI_BYTES)?);
        Ok(IniBackupArtifact { path, sha256 })
    }
}

impl PhpIniStore for WindowsPhpIniBackupStore {
    fn template(&self, executable: &Path) -> Result<Option<(PathBuf, String)>, PortError> {
        Ok(
            cxszn_menv_core::windows::php_ini::version_ini_template(executable)?
                .map(|(path, text)| (path.into(), text)),
        )
    }

    fn target_path(&self, executable: &Path) -> Result<PathBuf, PortError> {
        version_ini_path(executable)
    }

    fn legacy_path(&self, executable: &Path) -> Result<Option<PathBuf>, PortError> {
        let legacy = php_ini_path(&self.data_root, executable)?;
        Ok(self.exists(&legacy)?.then_some(legacy))
    }

    fn retire_legacy(
        &self,
        executable: &Path,
        plan_id: &str,
        expected: &[u8],
    ) -> Result<(), PortError> {
        retire_legacy_ini(&self.data_root, executable, plan_id, expected)
    }

    fn exists(&self, path: &Path) -> Result<bool, PortError> {
        ensure_no_reparse(path, true)?;
        path.try_exists()
            .map_err(|e| PortError::Platform(format!("inspect PHP configuration: {e}")))
    }

    fn extensions(&self, directory: &Path) -> Result<Vec<String>, PortError> {
        extension_files(directory)
    }

    fn publish(
        &self,
        executable: &Path,
        plan_id: &str,
        expected: Option<&[u8]>,
        content: &[u8],
    ) -> Result<(), PortError> {
        let id = uuid::Uuid::parse_str(plan_id)
            .map_err(|_| PortError::InvalidPath("configuration plan id must be a UUID".into()))?;
        publish_version_ini(executable, id.as_u128(), expected, content)
    }
}

#[cfg(test)]
#[path = "php_ini_backup_tests.rs"]
mod tests;
