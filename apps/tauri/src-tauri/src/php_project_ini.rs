//! Project configuration is written only at the private, derived path.
use super::*;
use crate::web_server::LocalServers;
use cxszn_menv_core::domain::{Ownership, RuntimeFamily};
use cxszn_menv_core::ports::{IniBackupArtifact, PhpIniBackupStore, PortError};
use cxszn_menv_core::windows::{php_ini, site_project};

#[cfg(test)]
#[path = "php_project_ini_live_tests.rs"]
mod live_tests;

pub(super) struct WindowsProjectIniStore {
    version: WindowsPhpIniBackupStore,
    project: PhpIniProject,
    managed: bool,
}

// Rebuilt for read, plan, confirmation and apply under the current website state.
pub(super) fn project_store(
    input: &PhpIniProject,
    runtime_id: &str,
    snapshot: &EnvironmentSnapshot,
    servers: &LocalServers,
    data: &Path,
    client: &Path,
) -> Result<WindowsProjectIniStore, ApplicationError> {
    let runtime = snapshot
        .runtimes
        .iter()
        .find(|r| r.id.as_str() == runtime_id && r.family == RuntimeFamily::Php)
        .ok_or(ApplicationError::RuntimeNotFound)?;
    let base = servers.checked_root(snapshot, Path::new(&input.project_root), data, client)?;
    let root = site_project::resolve_docroot(&base, &input.run_directory)?;
    let target = php_ini::project_ini_path(&base, &input.run_directory)?;
    let context = website_project::Context {
        servers,
        snapshot,
        data,
        client,
    };
    // A missing file is valid at this stage. Every other site's public root
    // remains protected, including a stopped site or a previous live instance.
    context.ini("custom", target.to_str(), None, &root, None, true)?;
    Ok(WindowsProjectIniStore {
        version: WindowsPhpIniBackupStore {
            data_root: data.to_owned(),
        },
        project: PhpIniProject {
            project_root: base.to_string_lossy().into_owned(),
            run_directory: input.run_directory.clone(),
        },
        managed: runtime.ownership == Ownership::Managed,
    })
}

impl PhpIniBackupStore for WindowsProjectIniStore {
    fn source_path(
        &self,
        executable: &Path,
        _: Option<&str>,
    ) -> Result<Option<PathBuf>, PortError> {
        let path = self.target_path(executable)?;
        Ok(self.exists(&path)?.then_some(path))
    }

    fn read_source(&self, path: &Path) -> Result<Vec<u8>, PortError> {
        self.version.read_source(path)
    }

    fn create_backup(&self, id: &str, contents: &[u8]) -> Result<IniBackupArtifact, PortError> {
        self.version.create_backup(id, contents)
    }

    fn get_backup(&self, id: &str) -> Result<IniBackupArtifact, PortError> {
        self.version.get_backup(id)
    }
}

impl PhpIniStore for WindowsProjectIniStore {
    fn project(&self) -> Option<&PhpIniProject> {
        Some(&self.project)
    }

    fn target_path(&self, _: &Path) -> Result<PathBuf, PortError> {
        php_ini::project_ini_path(
            Path::new(&self.project.project_root),
            &self.project.run_directory,
        )
    }

    fn template(&self, executable: &Path) -> Result<Option<(PathBuf, String)>, PortError> {
        let source =
            php_ini::effective_ini_path(&self.version.data_root, executable, self.managed)?;
        if !self.exists(&source)? {
            return Ok(None);
        }
        let content = String::from_utf8(self.read_source(&source)?)
            .map_err(|_| PortError::InvalidPath("请先将 PHP 版本配置保存为 UTF-8 文本。".into()))?;
        Ok(Some((source, content)))
    }

    fn exists(&self, path: &Path) -> Result<bool, PortError> {
        self.version.exists(path)
    }

    fn extensions(&self, directory: &Path) -> Result<Vec<String>, PortError> {
        self.version.extensions(directory)
    }

    fn publish(
        &self,
        _: &Path,
        plan_id: &str,
        expected: Option<&[u8]>,
        content: &[u8],
    ) -> Result<(), PortError> {
        let id = Uuid::parse_str(plan_id)
            .map_err(|_| PortError::InvalidPath("无效的项目配置计划。".into()))?;
        php_ini::publish_project_ini(
            Path::new(&self.project.project_root),
            &self.project.run_directory,
            id.as_u128(),
            expected,
            content,
        )
    }
}
