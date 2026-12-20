use super::*;
use cxszn_menv_core::{
    application::client_update::{ClientUpdates, DownloadedUpdate, UpdateAction},
    ports::PortError,
    windows::{
        client_update::{self, ClientUpdateInfo, ClientUpdatePlan},
        SqliteEnvironmentStore,
    },
};
use tauri::Manager;

pub(super) type Updates = ClientUpdates<ClientUpdatePlan>;

fn reply<T>(result: Result<T, ApplicationError>) -> Envelope<T> {
    let error = match result {
        Ok(value) => return Envelope::success(value),
        Err(error) => error,
    };
    let mut payload = error_payload(&error);
    payload.message = match error {
        ApplicationError::Port(PortError::Platform(msg)) if msg == "OPERATION_CANCELLED" => {
            payload.code = msg;
            "已取消下载。".into()
        }
        ApplicationError::Port(PortError::Platform(msg)) => msg,
        ApplicationError::OperationBusy => "另一个任务正在执行，请稍后重试。".into(),
        ApplicationError::OperationNotFound
        | ApplicationError::StateChanged
        | ApplicationError::ConfirmationInvalid
        | ApplicationError::PlanExpired => "此更新计划或确认已失效，请重新检查 MEnv 更新。".into(),
        _ => "无法完成客户端更新，请重新检查更新。".into(),
    };
    Envelope {
        schema_version: "1".into(),
        request_id: Uuid::new_v4().to_string(),
        ok: false,
        result: None,
        error: Some(payload),
    }
}

async fn background<T: Send + 'static>(
    task: impl FnOnce() -> Result<T, ApplicationError> + Send + 'static,
) -> Envelope<T> {
    reply(
        tauri::async_runtime::spawn_blocking(task)
            .await
            .unwrap_or_else(|_| Err(PortError::Platform("更新任务未完成，请重试。".into()).into())),
    )
}

#[tauri::command]
pub(super) async fn check_client_update(app: tauri::AppHandle) -> Envelope<ClientUpdateInfo> {
    let updates = app.state::<AppState>().client_updates.clone();
    background(move || {
        let (mut info, plan) = client_update::check()?;
        info.plan_id = updates.replace(plan)?;
        Ok(info)
    })
    .await
}

#[tauri::command]
pub(super) fn confirm_client_update(
    state: State<'_, AppState>,
    plan_id: String,
    action: UpdateAction,
    idempotency_key: String,
) -> Envelope<String> {
    reply(
        state
            .client_updates
            .confirm(&plan_id, action, &idempotency_key),
    )
}

fn audit(plan: &ClientUpdatePlan, plan_id: &str, status: &str) -> Result<(), ApplicationError> {
    let record = serde_json::json!({"actor":"desktop","requestId":plan_id,"version":plan.version(),"status":status});
    SqliteEnvironmentStore::default_for_current_user()
        .append_install_journal_row(Path::new("client-update"), &record.to_string())
        .map_err(|_| PortError::Platform("无法记录更新操作，请检查应用数据目录。".into()))?;
    Ok(())
}

#[tauri::command]
pub(super) async fn download_client_update(
    app: tauri::AppHandle,
    plan_id: String,
    token: String,
    idempotency_key: String,
    progress: tauri::ipc::Channel<u64>,
) -> Envelope<DownloadedUpdate> {
    let updates = app.state::<AppState>().client_updates.clone();
    background(move || {
        updates.download(&plan_id, &token, &idempotency_key, |plan, cancel| {
            let root = current_data_root()?;
            audit(plan, &plan_id, "download_requested")?;
            let result = plan.download(&root, cancel, |bytes| {
                if progress.send(bytes).is_err() {
                    cancel.store(true, std::sync::atomic::Ordering::Release);
                }
            });
            let status = match &result {
                Ok(_) => "download_verified",
                Err(PortError::Platform(message)) if message == "OPERATION_CANCELLED" => {
                    "download_cancelled"
                }
                Err(_) => "download_failed",
            };
            audit(plan, &plan_id, status)?;
            Ok(result?)
        })
    })
    .await
}

#[tauri::command]
pub(super) fn cancel_client_update(state: State<'_, AppState>, plan_id: String) -> Envelope<()> {
    reply(state.client_updates.cancel(&plan_id))
}

#[tauri::command]
pub(super) async fn open_client_update_folder(
    app: tauri::AppHandle,
    plan_id: String,
) -> Envelope<()> {
    let updates = app.state::<AppState>().client_updates.clone();
    background(move || {
        let plan = updates.downloaded_plan(&plan_id)?;
        Ok(plan.open(&current_data_root()?, false)?)
    })
    .await
}

fn launch_when_idle(
    running: Result<bool, ApplicationError>,
    launch: impl FnOnce() -> Result<(), ApplicationError>,
) -> Result<(), ApplicationError> {
    if running? {
        return Err(PortError::Platform(
            "请先在网站管理中停止运行中的网站，再打开升级向导。".into(),
        )
        .into());
    }
    launch()
}

#[tauri::command]
pub(super) async fn install_client_update(
    app: tauri::AppHandle,
    plan_id: String,
    token: String,
    idempotency_key: String,
) -> Envelope<()> {
    background(move || {
        let _operation = acquire_runtime_operation_lock()?;
        let state = app.state::<AppState>();
        let mut servers = state.servers()?;
        state
            .client_updates
            .install(&plan_id, &token, &idempotency_key, |plan| {
                let running = servers
                    .refresh()
                    .map(|_| servers.running().next().is_some())
                    .map_err(|_| {
                        PortError::Platform("无法确认网站状态，请先检查网站管理。".into()).into()
                    });
                launch_when_idle(running, || {
                    let root = current_data_root()?;
                    audit(plan, &plan_id, "installer_requested")?;
                    Ok(plan.open(&root, true)?)
                })
            })?;
        // Let the interactive NSIS wizard take over only after a successful spawn.
        app.exit(0);
        Ok(())
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_or_unknown_sites_refuse_launch() {
        let mut attempts = 0;
        for status in [Ok(true), Err(ApplicationError::OperationBusy), Ok(false)] {
            let allowed = matches!(status, Ok(false));
            assert_eq!(
                launch_when_idle(status, || {
                    attempts += 1;
                    Ok(())
                })
                .is_ok(),
                allowed
            );
        }
        assert_eq!(attempts, 1);
    }

    #[test]
    fn reports_cancellation_without_raw_adapter_details() {
        let response = reply::<()>(Err(PortError::Platform("OPERATION_CANCELLED".into()).into()));
        let error = response.error.unwrap();
        assert_eq!(error.code, "OPERATION_CANCELLED");
        assert!(error.message.contains("已取消"));
    }
}
