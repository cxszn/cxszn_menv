use super::*;
use cxszn_menv_core::domain::{ManualPhpRemoval, RuntimeFamily, RuntimeId};
use cxszn_menv_core::ports::PortError;
use cxszn_menv_core::windows::{catalog::client_directory, php_files::WindowsPhpFileStore};
use tauri::Manager;

#[cfg(test)]
#[path = "php_files_live_tests.rs"]
mod live_tests;

pub(super) fn files() -> Result<WindowsPhpFileStore, ApplicationError> {
    Ok(WindowsPhpFileStore {
        client_dir: client_directory()?,
        data_root: current_data_root()?,
    })
}

fn overlaps_website(
    directory: &Path,
    docroot: &str,
    project: Option<&cxszn_menv_core::domain::PhpSiteProject>,
) -> Result<bool, PortError> {
    use cxszn_menv_core::windows::php_server;
    let root = project.map_or(docroot, |p| &p.project_root);
    if php_server::directories_overlap(directory, Path::new(root))? {
        return Ok(true);
    }
    match project.and_then(website_project::custom_ini_parent) {
        Some(parent) => php_server::contains_directory(directory, parent),
        None => Ok(false),
    }
}

pub(super) fn check_sites(
    sites: &[web_server::PhpServerInfo],
    id: &str,
    directory: &Path,
    migrating: bool,
) -> Result<(), ApplicationError> {
    let mut affected = Vec::new();
    for site in sites {
        let label = || format!("{}（{}）", site.name, site.port);
        if overlaps_website(directory, &site.docroot, site.project.as_ref())? {
            return Err(PortError::InvalidPath(format!(
                "PHP 目录与网站 {} 的项目或独立配置重叠，已阻止文件操作。请先将网站文件移至独立目录。",
                label()
            ))
            .into());
        }
        if migrating && site.uses_php(id, &directory.join("php.exe")) {
            affected.push(label());
        }
    }
    if !affected.is_empty() {
        return Err(PortError::Platform(format!(
            "迁移前请先停止使用该 PHP 的网站：{}。",
            affected.join("、")
        ))
        .into());
    }
    Ok(())
}

pub(super) fn protect_saved_sites(
    sites: &[cxszn_menv_core::domain::PhpSite],
    directory: &Path,
) -> Result<(), ApplicationError> {
    for site in sites {
        if overlaps_website(directory, &site.docroot, site.project.as_ref())? {
            return Err(PortError::InvalidPath(format!(
                "PHP 目录与已保存网站“{}”的项目或独立配置重叠，请先更改网站目录并移出项目文件。",
                site.name
            ))
            .into());
        }
    }
    Ok(())
}

fn check_file_sites(
    state: &AppState,
    request: &ChangeRequest,
    manual: Option<ManualPhpRemoval>,
) -> Result<(), ApplicationError> {
    if manual == Some(ManualPhpRemoval::Unregister) {
        return Ok(());
    }
    let id = request
        .runtime_id
        .as_ref()
        .ok_or(ApplicationError::MissingRuntimeId)?
        .as_str();
    let sites = state.servers()?.list()?;
    // Use the registered path, never a path supplied by the webview. The application
    // service handles missing runtimes and idempotent replay of a completed removal.
    let snapshot = state.service.get_environment_state()?;
    let Some(runtime) = snapshot
        .runtimes
        .iter()
        .find(|runtime| runtime.id.as_str() == id)
    else {
        return Ok(());
    };
    let directory = Path::new(&runtime.executable_path)
        .parent()
        .ok_or_else(|| PortError::InvalidPath("无法核对 PHP 安装目录。".into()))?;
    protect_saved_sites(&snapshot.php_sites, directory)?;
    check_sites(
        &sites,
        id,
        directory,
        request.action == ChangeAction::Migrate,
    )
}

pub(super) fn validate_file_approval(
    state: &AppState,
    plan: &ChangePlan,
) -> Result<(), ApplicationError> {
    check_file_sites(
        state,
        &plan.request,
        plan.php_files.as_ref().and_then(|c| c.manual_removal),
    )?;
    state.service.validate_php_file_approval(plan, &files()?)
}

#[tauri::command]
pub(super) async fn plan_php_files(
    app: tauri::AppHandle,
    action: ChangeAction,
    runtime_id: String,
    idempotency_key: String,
    manual_removal: Option<ManualPhpRemoval>,
) -> Envelope<ChangePlan> {
    let result = (|| {
        let _lock = acquire_runtime_operation_lock()?;
        let state = app.state::<AppState>();
        let request = ChangeRequest {
            action,
            family: RuntimeFamily::Php,
            runtime_id: Some(
                RuntimeId::new(runtime_id).map_err(|_| ApplicationError::MissingRuntimeId)?,
            ),
            target_runtime_id: None,
            idempotency_key,
            actor: "desktop-ui".into(),
        };
        check_file_sites(&state, &request, manual_removal)?;
        match manual_removal {
            Some(mode) => state
                .service
                .plan_manual_php_removal(request, mode, &files()?),
            None => state.service.plan_php_files(request, &files()?),
        }
    })();
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) async fn apply_php_files(
    app: tauri::AppHandle,
    plan: ChangePlan,
    confirmation_token: Option<ConfirmationToken>,
) -> Envelope<OperationReceipt> {
    let result = (|| {
        let _lock = acquire_runtime_operation_lock()?;
        let state = app.state::<AppState>();
        check_file_sites(
            &state,
            &plan.request,
            plan.php_files.as_ref().and_then(|c| c.manual_removal),
        )?;
        // The next status query reaps exited children. Unregister keeps the process alive.
        state
            .service
            .apply_php_files(&plan, confirmation_token.as_ref(), &files()?)
    })();
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) async fn retry_php_cleanup(
    app: tauri::AppHandle,
    operation_id: String,
) -> Envelope<OperationReceipt> {
    let result = (|| {
        let _lock = acquire_runtime_operation_lock()?;
        let state = app.state::<AppState>();
        let op = state.service.get_operation_status(&operation_id)?;
        if let Some(change) = &op.php_cleanup {
            if let Some(retired) =
                cxszn_menv_core::windows::php_files::retired_install_directory(change, &op.plan_id)?
            {
                protect_saved_sites(&state.service.get_environment_state()?.php_sites, &retired)?;
                check_sites(
                    &state.servers()?.list()?,
                    op.runtime_id.as_str(),
                    &retired,
                    false,
                )?;
            }
        }
        state.service.retry_php_cleanup(&operation_id, &files()?)
    })();
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}
