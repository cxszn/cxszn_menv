use super::*;
use crate::web_server::{LocalServers, PhpServerInfo, PhpServerStartRequest, StartMode};
use cxszn_menv_core::application::{Orchestrator, PhpSiteDraft};
use cxszn_menv_core::domain::{Availability, Health, PhpSite, RuntimeFamily};
use cxszn_menv_core::ports::{EnvironmentStore, PortError, UserPathStore};
use cxszn_menv_core::windows::{catalog, php_ini, web_actions};
use tauri::Manager;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SiteView {
    #[serde(flatten)]
    site: PhpSite,
    problem: Option<String>,
    can_diagnose: bool,
}

fn saved<'a>(snapshot: &'a EnvironmentSnapshot, id: &str) -> Result<&'a PhpSite, PortError> {
    snapshot
        .php_sites
        .iter()
        .find(|s| s.id == id)
        .ok_or(PortError::PhpSiteNotFound)
}

fn check_binding(site: &PhpSite, snapshot: &EnvironmentSnapshot) -> Result<(), PortError> {
    let path = Path::new(&site.executable_path);
    if site.binding_removed
        || !snapshot.runtimes.iter().any(|r| {
            r.id == site.runtime_id
                && r.family == RuntimeFamily::Php
                && r.version.as_ref() == Some(&site.version)
                && r.executable_path
                    .eq_ignore_ascii_case(&site.executable_path)
                && r.health != Health::Error
                && matches!(
                    r.availability,
                    Availability::Managed | Availability::Manual | Availability::DetectedUnmanaged
                )
        })
        || !path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("php.exe"))
        || php_ini::local_path(path).is_err()
        || php_ini::ensure_no_reparse(path, false).is_err()
        || !path.is_file()
    {
        return Err(PortError::PhpSiteBindingUnavailable);
    }
    Ok(())
}

fn has_ini_source(site: &PhpSite) -> bool {
    site.project
        .as_ref()
        .is_some_and(|project| matches!(project.ini_mode.as_str(), "version" | "custom"))
}

fn site_view(
    servers: &LocalServers,
    site: &PhpSite,
    snapshot: &EnvironmentSnapshot,
    data: &Path,
    client: &Path,
) -> SiteView {
    // The desktop polls current processes separately from saved site readiness.
    let can_ignore_ini = has_ini_source(site);
    let (problem, can_diagnose) = match check_binding(site, snapshot) {
        Err(error) => (Some(error.to_string()), false),
        Ok(()) => {
            let validate = |ignore_ini| {
                website_project::validate_saved(
                    servers, snapshot, site, data, client, true, ignore_ini,
                )
            };
            match validate(false) {
                Ok(_) => (None, can_ignore_ini),
                Err(error) => (
                    Some(website_project::message(error)),
                    can_ignore_ini && validate(true).is_ok(),
                ),
            }
        }
    };
    SiteView {
        site: site.clone(),
        can_diagnose,
        problem,
    }
}

fn plan_site<S: EnvironmentStore, P: UserPathStore>(
    service: &Orchestrator<S, P>,
    servers: &mut LocalServers,
    mut draft: Option<PhpSiteDraft>,
    site_id: Option<String>,
    key: String,
    data: &Path,
    client: &Path,
) -> Result<ChangePlan, ApplicationError> {
    let snapshot = service.get_environment_state()?;
    let existing = site_id
        .as_deref()
        .map(|id| saved(&snapshot, id))
        .transpose()?;
    let (action, runtime_id) = if let Some(form) = draft.as_mut() {
        if form.id != site_id {
            return Err(ApplicationError::PlanTampered);
        }
        let root = if let Some(project) = &mut form.project {
            let base =
                servers.checked_root(&snapshot, Path::new(&project.project_root), data, client)?;
            let root = cxszn_menv_core::windows::site_project::resolve_docroot(
                &base,
                &project.run_directory,
            )?;
            if !root
                .to_string_lossy()
                .eq_ignore_ascii_case(&form.docroot.replace('/', "\\"))
            {
                return Err(PortError::InvalidPath(
                    "实际运行目录与项目中的选择不一致，请重新检查。".into(),
                )
                .into());
            }
            project.project_root = base.to_string_lossy().into_owned();
            root
        } else {
            servers.checked_root(&snapshot, Path::new(&form.docroot), data, client)?
        };
        form.docroot = root.to_string_lossy().into_owned();
        (ChangeAction::SaveSite, form.runtime_id.clone())
    } else {
        (
            ChangeAction::RemoveSite,
            existing
                .ok_or(PortError::PhpSiteNotFound)?
                .runtime_id
                .clone(),
        )
    };
    let active = servers.list()?;
    let running = active
        .iter()
        .find(|s| site_id.is_some() && s.site_id == site_id);
    let request = ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(runtime_id),
        target_runtime_id: None,
        actor: "desktop-ui".into(),
        idempotency_key: key,
    };
    let plan = service.plan_php_site(
        request,
        draft,
        site_id.as_deref(),
        running.map(|s| s.server_id.as_str()),
    )?;
    check_plan(&plan, &snapshot, servers, data, client)?;
    Ok(plan)
}

fn check_plan(
    plan: &ChangePlan,
    snapshot: &EnvironmentSnapshot,
    servers: &mut LocalServers,
    data: &Path,
    client: &Path,
) -> Result<(), ApplicationError> {
    let change = plan
        .php_site
        .as_ref()
        .ok_or(ApplicationError::PlanTampered)?;
    let site = &change.site;
    let active = servers.list()?;
    let running = active.iter().find(|s| s.site_id.as_ref() == Some(&site.id));
    if running.map(|s| &s.server_id) != change.server_id.as_ref() {
        return Err(ApplicationError::StateChanged);
    }
    if plan.request.action == ChangeAction::SaveSite {
        check_binding(site, snapshot)?;
        website_project::validate_saved(servers, snapshot, site, data, client, false, false)?;
        let unchanged = snapshot.php_sites.iter().any(|old| {
            old.id == site.id
                && old
                    .executable_path
                    .eq_ignore_ascii_case(&site.executable_path)
                && old.docroot.eq_ignore_ascii_case(&site.docroot)
        });
        web_server::check_live_site_target(&active, site, change.allow_duplicate || unchanged)?;
    } else if plan.request.action != ChangeAction::RemoveSite {
        return Err(ApplicationError::UnsupportedChangeAction);
    }
    Ok(())
}

pub(super) fn validate_site_approval(
    state: &AppState,
    plan: &ChangePlan,
) -> Result<(), ApplicationError> {
    state.service.validate_php_site_approval(plan)?;
    let snapshot = state.service.get_environment_state()?;
    let mut servers = state.servers()?;
    check_plan(
        plan,
        &snapshot,
        &mut servers,
        &current_data_root()?,
        &catalog::client_directory()?,
    )
}

fn apply_site<S: EnvironmentStore, P: UserPathStore>(
    service: &Orchestrator<S, P>,
    servers: &mut LocalServers,
    plan: &ChangePlan,
    token: &ConfirmationToken,
    data: &Path,
    client: &Path,
) -> Result<OperationReceipt, ApplicationError> {
    if !matches!(
        plan.request.action,
        ChangeAction::RemoveSite | ChangeAction::SaveSite
    ) {
        return Err(ApplicationError::UnsupportedChangeAction);
    }
    if let Some(receipt) = service.validate_change(plan, Some(token))? {
        return Ok(receipt);
    }
    check_plan(
        plan,
        &service.get_environment_state()?,
        servers,
        data,
        client,
    )?;
    // Editing never interrupts the existing instance. Removal is bound to
    // the exact server reviewed by the user, including the stopped case.
    let stop_id = plan
        .php_site
        .as_ref()
        .and_then(|change| change.server_id.as_deref())
        .filter(|_| plan.request.action == ChangeAction::RemoveSite);
    if let Some(id) = stop_id {
        servers.stop(id)?;
    }
    match service.apply_php_site(plan, Some(token)) {
        Err(error) if stop_id.is_some() => Err(PortError::Platform(format!(
            "网站已停止，移除配置未完成。请刷新后重新操作。{error}"
        ))
        .into()),
        result => result,
    }
}

fn start_saved(
    servers: &mut LocalServers,
    snapshot: &EnvironmentSnapshot,
    site_id: &str,
    data: &Path,
    client: &Path,
    server_id: &str,
    mode: StartMode<'_>,
) -> Result<PhpServerInfo, ApplicationError> {
    let site = saved(snapshot, site_id)?;
    if matches!(mode, StartMode::Diagnostic { .. }) && !has_ini_source(site) {
        return Err(PortError::InvalidPath("该网站的正常启动已无需 php.ini。".into()).into());
    }
    check_binding(site, snapshot)?;
    cxszn_menv_core::windows::php::verify_site_version(
        Path::new(&site.executable_path),
        &site.version,
    )?;
    let request = PhpServerStartRequest {
        runtime_id: site.runtime_id.as_str().into(),
        name: Some(site.name.clone()),
        site_id: Some(site.id.clone()),
        docroot: site.docroot.clone(),
        port: site.port,
        host: "127.0.0.1".into(),
        // A second saved configuration for this root required explicit approval.
        allow_duplicate: true,
    };
    servers.start(snapshot, &request, data, client, server_id, mode)
}

#[tauri::command]
pub(super) async fn list_php_sites(app: tauri::AppHandle) -> Envelope<Vec<SiteView>> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = (|| {
            let state = app.state::<AppState>();
            let snapshot = state.service.get_environment_state()?;
            let data = current_data_root()?;
            let client = catalog::client_directory()?;
            let mut servers = state.servers()?;
            servers.refresh()?;
            Ok(snapshot
                .php_sites
                .iter()
                .map(|site| site_view(&servers, site, &snapshot, &data, &client))
                .collect())
        })();
        result
            .map(Envelope::success)
            .unwrap_or_else(Envelope::failure)
    })
    .await
    .unwrap_or_else(|e| {
        Envelope::failure(PortError::Platform(format!("网站列表读取失败。{e}")).into())
    })
}

#[tauri::command]
pub(super) async fn plan_php_site(
    app: tauri::AppHandle,
    draft: Option<PhpSiteDraft>,
    site_id: Option<String>,
    idempotency_key: String,
) -> Envelope<ChangePlan> {
    let result = (|| {
        let _lock = acquire_runtime_operation_lock()?;
        let state = app.state::<AppState>();
        let mut servers = state.servers()?;
        plan_site(
            &state.service,
            &mut servers,
            draft,
            site_id,
            idempotency_key,
            &current_data_root()?,
            &catalog::client_directory()?,
        )
    })();
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) async fn apply_php_site(
    app: tauri::AppHandle,
    plan: ChangePlan,
    confirmation_token: ConfirmationToken,
) -> Envelope<OperationReceipt> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = (|| {
            let _lock = acquire_runtime_operation_lock()?;
            let state = app.state::<AppState>();
            let mut servers = state.servers()?;
            apply_site(
                &state.service,
                &mut servers,
                &plan,
                &confirmation_token,
                &current_data_root()?,
                &catalog::client_directory()?,
            )
        })();
        result
            .map(Envelope::success)
            .unwrap_or_else(Envelope::failure)
    })
    .await
    .unwrap_or_else(|e| {
        Envelope::failure(PortError::Platform(format!("网站变更未完成。{e}")).into())
    })
}

#[tauri::command]
pub(super) async fn start_php_site(
    app: tauri::AppHandle,
    site_id: String,
) -> Envelope<PhpServerInfo> {
    web_server::start_request(app, move |servers, snapshot, data, client, id| {
        start_saved(
            servers,
            snapshot,
            &site_id,
            data,
            client,
            id,
            StartMode::Normal,
        )
    })
    .await
}

#[tauri::command]
pub(super) async fn diagnose_php_site(
    app: tauri::AppHandle,
    site_id: String,
    expected_server_id: Option<String>,
) -> Envelope<PhpServerInfo> {
    web_server::start_request(app, move |servers, snapshot, data, client, id| {
        start_saved(
            servers,
            snapshot,
            &site_id,
            data,
            client,
            id,
            StartMode::Diagnostic {
                expected_server_id: expected_server_id.as_deref(),
            },
        )
    })
    .await
}

#[tauri::command]
pub(super) fn open_php_site_directory(state: State<'_, AppState>, site_id: String) -> Envelope<()> {
    let result = (|| {
        let snapshot = state.service.get_environment_state()?;
        let site = saved(&snapshot, &site_id)?;
        let root = state.servers()?.checked_root(
            &snapshot,
            Path::new(&site.docroot),
            &current_data_root()?,
            &catalog::client_directory()?,
        )?;
        web_actions::open_site_directory(&root)?;
        Ok(())
    })();
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[cfg(test)]
#[path = "website_project_live_tests.rs"]
mod project_live_tests;

#[cfg(test)]
#[path = "website_live_tests.rs"]
mod live_tests;

#[cfg(test)]
#[path = "website_tests.rs"]
mod tests;
