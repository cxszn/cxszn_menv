use super::*;
use cxszn_menv_core::{
    domain::{Availability, PhpExtensionAction, RuntimeFamily, RuntimeId, RuntimeRecord},
    ports::PortError,
    windows::{
        catalog,
        php_extension_probe::{probe, ExtensionProbe},
        php_extensions::{extension_options, ExtensionOption},
        php_ini,
        php_upgrade::bundled,
        site_requirements::{self, RequirementReport},
    },
};
use std::collections::BTreeMap;
use tauri::Manager;

#[cfg(test)]
#[path = "site_extensions_live_tests.rs"]
mod live_tests;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ExtensionReport {
    built_in: BTreeMap<String, String>,
    bundled: Vec<String>,
    loaded: Option<BTreeMap<String, String>>,
    ini_path: Option<PathBuf>,
    had_startup_diagnostics: bool,
    options: Vec<ExtensionOption>,
    warnings: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SiteReport {
    ini_path: Option<PathBuf>,
    #[serde(flatten)]
    report: RequirementReport,
}

async fn background<T: Serialize + Send + 'static>(
    app: tauri::AppHandle,
    task: impl FnOnce(&AppState) -> Result<T, ApplicationError> + Send + 'static,
) -> Envelope<T> {
    let result = tauri::async_runtime::spawn_blocking(move || {
        let _lock = acquire_runtime_operation_lock()?;
        task(&app.state::<AppState>())
    })
    .await
    .unwrap_or_else(|e| Err(PortError::Platform(format!("PHP 扩展操作未完成。{e}")).into()));
    result
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

fn checked_probe(
    runtime: &RuntimeRecord,
    data: &Path,
    ini: Option<&Path>,
) -> Result<ExtensionProbe, PortError> {
    let exe = Path::new(&runtime.executable_path);
    if runtime.family != RuntimeFamily::Php
        || !matches!(
            runtime.availability,
            Availability::Managed | Availability::Manual | Availability::DetectedUnmanaged
        )
        || RuntimeId::windows_php(&runtime.executable_path)
            .as_ref()
            .ok()
            != Some(&runtime.id)
        || exe.parent().is_none_or(|parent| {
            parent
                .as_os_str()
                .eq_ignore_ascii_case(data.join("bin").as_os_str())
        })
    {
        return Err(PortError::PhpSiteBindingUnavailable);
    }
    let build = probe(exe, ini)?;
    if runtime.version.as_ref() != Some(&build.version) {
        return Err(PortError::InvalidPath(
            "实际 PHP 版本与登记不符，请重新扫描环境。".into(),
        ));
    }
    Ok(build)
}

fn inventory(
    runtime: &RuntimeRecord,
    data: &Path,
    ini: Option<PathBuf>,
    check_loaded: bool,
) -> Result<ExtensionReport, ApplicationError> {
    let base = checked_probe(runtime, data, None)?;
    let mut warnings = Vec::new();
    let options = match extension_options(runtime, &base) {
        Ok(items) => items,
        Err(error) => {
            warnings.push(format!("无法核对可安装扩展，已暂停文件操作。{error}"));
            Vec::new()
        }
    };
    let directory = Path::new(&runtime.executable_path).with_file_name("ext");
    let bundled = php_ini::extension_files(&directory)?
        .iter()
        .filter_map(|file| {
            let file = file.to_ascii_lowercase();
            let name = file.strip_prefix("php_")?.strip_suffix(".dll")?;
            bundled(name).then(|| name.to_owned())
        })
        .collect();
    let actual = if check_loaded {
        let file = ini.as_deref().ok_or_else(|| {
            PortError::InvalidPath("当前配置还未创建，请先保存 php.ini 再检查加载状态。".into())
        })?;
        Some(checked_probe(runtime, data, Some(file))?)
    } else {
        None
    };
    Ok(ExtensionReport {
        had_startup_diagnostics: base.had_startup_diagnostics
            || actual.as_ref().is_some_and(|p| p.had_startup_diagnostics),
        built_in: base.modules,
        loaded: actual.map(|p| p.modules),
        ini_path: ini,
        options,
        bundled,
        warnings,
    })
}

#[tauri::command]
pub(super) async fn list_php_extensions(
    app: tauri::AppHandle,
    runtime_id: String,
    check_loaded: bool,
    project: Option<PhpIniProject>,
) -> Envelope<ExtensionReport> {
    background(app, move |state| {
        let snapshot = state.service.get_environment_state()?;
        let runtime = snapshot
            .runtimes
            .iter()
            .find(|r| r.id.as_str() == runtime_id)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        let data = current_data_root()?;
        let ini = if let Some(project) = project {
            let files = ini_store(state, &runtime_id, Some(&project))?;
            files.target_path(Path::new(&runtime.executable_path))?
        } else {
            website_project::version_config(&data, runtime)?
        };
        let ini = php_ini::local_path(&ini).map(PathBuf::from)?;
        let exists = ini
            .try_exists()
            .map_err(|e| PortError::Platform(format!("无法检查配置文件。{e}")))?;
        inventory(runtime, &data, exists.then_some(ini), check_loaded)
    })
    .await
}

fn check_selection(
    selection: website_project::ExtensionSelection<'_>,
    data: &Path,
) -> Result<SiteReport, ApplicationError> {
    let loaded = checked_probe(selection.runtime, data, selection.ini.as_deref())?;
    let mut report = site_requirements::check(&selection.root, selection.laravel, &loaded.modules)?;
    if loaded.had_startup_diagnostics {
        report
            .warnings
            .push("PHP 启动时有诊断信息，请在扩展页核对未加载的模块。".into());
    }
    Ok(SiteReport {
        ini_path: selection.ini,
        report,
    })
}

#[tauri::command]
pub(super) async fn check_php_site_extensions(
    app: tauri::AppHandle,
    input: website_project::InspectionInput,
) -> Envelope<SiteReport> {
    background(app, move |state| {
        let snapshot = state.service.get_environment_state()?;
        let data = current_data_root()?;
        let client = catalog::client_directory()?;
        let mut servers = state.servers()?;
        servers.refresh()?;
        let ctx = website_project::Context {
            servers: &servers,
            snapshot: &snapshot,
            data: &data,
            client: &client,
        };
        let selected = ctx.extension_selection(&input)?;
        check_selection(selected, &data)
    })
    .await
}

fn check_active(
    state: &AppState,
    request: &ChangeRequest,
    action: PhpExtensionAction,
) -> Result<(), ApplicationError> {
    let id = request
        .runtime_id
        .as_ref()
        .ok_or(ApplicationError::MissingRuntimeId)?;
    let (runtime, saved) = state.service.php_extension_runtime(id)?;
    let exe = Path::new(&runtime.executable_path);
    let directory = exe.parent().ok_or(PortError::PhpSiteBindingUnavailable)?;
    let running = state.servers()?.list()?;
    php_files::protect_saved_sites(&saved, directory)?;
    php_files::check_sites(&running, id.as_str(), directory, false)?;
    if action != PhpExtensionAction::Install
        && running
            .iter()
            .any(|site| site.uses_php(id.as_str(), exe) && !site.diagnostic)
    {
        return Err(
            PortError::Platform("请先停止使用此 PHP 的网站，再升级或卸载扩展。".into()).into(),
        );
    }
    Ok(())
}

#[tauri::command]
pub(super) async fn plan_php_extension(
    app: tauri::AppHandle,
    runtime_id: String,
    action: PhpExtensionAction,
    artifact_id: String,
    external_confirmed: bool,
    idempotency_key: String,
) -> Envelope<ChangePlan> {
    background(app, move |state| {
        let request = ChangeRequest {
            action: ChangeAction::ManagePhpExtension,
            family: RuntimeFamily::Php,
            runtime_id: Some(
                RuntimeId::new(runtime_id).map_err(|_| ApplicationError::MissingRuntimeId)?,
            ),
            target_runtime_id: None,
            actor: "desktop-ui".into(),
            idempotency_key,
        };
        check_active(state, &request, action)?;
        state.service.plan_php_extension(
            request,
            action,
            &artifact_id,
            external_confirmed,
            &php_files::files()?,
        )
    })
    .await
}

pub(super) fn validate_approval(
    state: &AppState,
    plan: &ChangePlan,
) -> Result<(), ApplicationError> {
    let binding = plan
        .php_extension
        .as_ref()
        .ok_or(ApplicationError::PlanTampered)?;
    check_active(state, &plan.request, binding.action)?;
    state
        .service
        .validate_php_extension_approval(plan, &php_files::files()?)
}

#[tauri::command]
pub(super) async fn apply_php_extension(
    app: tauri::AppHandle,
    plan: ChangePlan,
    confirmation_token: ConfirmationToken,
) -> Envelope<OperationReceipt> {
    background(app, move |state| {
        let binding = plan
            .php_extension
            .as_ref()
            .ok_or(ApplicationError::PlanTampered)?;
        check_active(state, &plan.request, binding.action)?;
        state
            .service
            .apply_php_extension(&plan, Some(&confirmation_token), &php_files::files()?)
    })
    .await
}
