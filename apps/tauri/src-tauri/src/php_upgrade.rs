use super::*;
use cxszn_menv_core::{
    domain::{RuntimeFamily, RuntimeId},
    ports::PortError,
    windows::{catalog, php_upgrade::WindowsPhpUpgradeStore},
};
use tauri::Manager;

#[cfg(test)]
#[path = "php_upgrade_live_tests.rs"]
mod live_tests;

pub(super) fn current_store() -> Result<WindowsPhpUpgradeStore, ApplicationError> {
    Ok(WindowsPhpUpgradeStore {
        client_dir: catalog::client_directory()?,
        data_root: current_data_root()?,
    })
}

#[tauri::command]
pub(super) async fn plan_php_upgrade(
    app: tauri::AppHandle,
    runtime_id: String,
    artifact_id: Option<String>,
    rollback_runtime_id: Option<String>,
    idempotency_key: String,
) -> Envelope<ChangePlan> {
    let result = (|| {
        let _lock = acquire_runtime_operation_lock()?;
        let (action, version) = match (&artifact_id, &rollback_runtime_id) {
            (Some(artifact), None) => {
                let catalog = catalog::embedded_php_catalog()
                    .map_err(|e| PortError::Platform(e.to_string()))?;
                let release = catalog
                    .artifacts
                    .iter()
                    .find(|item| &item.artifact_id == artifact)
                    .ok_or(ApplicationError::UnsupportedChangeAction)?;
                (ChangeAction::Upgrade, Some(release.version.clone()))
            }
            (None, Some(_)) => (ChangeAction::Rollback, None),
            _ => return Err(ApplicationError::UnsupportedChangeAction),
        };
        let request = ChangeRequest {
            action,
            family: RuntimeFamily::Php,
            runtime_id: Some(
                RuntimeId::new(runtime_id).map_err(|_| ApplicationError::MissingRuntimeId)?,
            ),
            target_runtime_id: rollback_runtime_id
                .map(RuntimeId::new)
                .transpose()
                .map_err(|_| ApplicationError::MissingTargetRuntimeId)?,
            actor: "desktop-ui".into(),
            idempotency_key,
        };
        app.state::<AppState>().service.plan_php_upgrade(
            request,
            artifact_id.as_deref(),
            version.as_deref(),
            &current_store()?,
        )
    })();
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) async fn apply_php_upgrade(
    app: tauri::AppHandle,
    plan: ChangePlan,
    confirmation_token: ConfirmationToken,
) -> Envelope<OperationReceipt> {
    // The signed downloader is blocking. Acquire and release the Windows mutex on this worker.
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _lock = acquire_runtime_operation_lock()?;
        app.state::<AppState>().service.apply_php_upgrade(
            &plan,
            Some(&confirmation_token),
            &current_store()?,
        )
    })
    .await
    .unwrap_or_else(|e| Err(PortError::Platform(format!("PHP 版本变更任务未完成。{e}")).into()));
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}
