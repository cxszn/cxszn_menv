use super::*;
use cxszn_menv_core::domain::{Availability, Health, RuntimeFamily};
use cxszn_menv_core::ports::PortError;
use cxszn_menv_core::windows::{php_ini, php_server, web_actions, web_diagnostics};
use tauri::Manager;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PhpServerStartRequest {
    #[serde(skip)]
    pub(super) site_id: Option<String>,
    pub(super) runtime_id: String,
    pub(super) docroot: String,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) name: Option<String>,
    #[serde(default)]
    pub(super) allow_duplicate: bool,
}

pub(super) enum StartMode<'a> {
    Normal,
    Diagnostic { expected_server_id: Option<&'a str> },
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PhpServerInfo {
    pub(super) server_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) site_id: Option<String>,
    pub(super) runtime_id: String,
    pub(super) name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) project: Option<cxszn_menv_core::domain::PhpSiteProject>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(super) diagnostic: bool,
    pub(super) port: u16,
    pid: u32,
    pub(super) executable_path: String,
    pub(super) version: String,
    pub(super) docroot: String,
    pub(super) endpoint: String,
    log_path: String,
}

struct Running {
    info: PhpServerInfo,
    process: php_server::PhpServer,
}

impl PhpServerInfo {
    pub(super) fn uses_php(&self, id: &str, executable: &Path) -> bool {
        self.runtime_id == id
            || self
                .executable_path
                .replace('/', "\\")
                .eq_ignore_ascii_case(&executable.to_string_lossy().replace('/', "\\"))
    }
}

pub(super) fn check_live_site_target(
    active: &[PhpServerInfo],
    site: &cxszn_menv_core::domain::PhpSite,
    allow_duplicate: bool,
) -> Result<(), PortError> {
    for other in active
        .iter()
        .filter(|s| s.site_id.as_ref() != Some(&site.id))
    {
        if other.port == site.port {
            return Err(PortError::PhpServerPortInUse(site.port));
        }
        if !allow_duplicate
            && other.uses_php(site.runtime_id.as_str(), Path::new(&site.executable_path))
            && other.docroot.eq_ignore_ascii_case(&site.docroot)
        {
            return Err(PortError::PhpSiteAlreadyRunning {
                server_id: other.server_id.clone(),
                label: format!("{}（{}）", other.name, other.endpoint),
            });
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct LocalServers {
    // Order is stable across list refreshes; identity is always the server ID.
    active: Vec<Running>,
    logs: HashSet<String>,
}

fn log_path(root: &Path, id: &str) -> PathBuf {
    root.join(r"logs\php-server").join(format!("{id}.log"))
}

fn site_name(input: Option<&str>, root: &Path) -> Result<String, PortError> {
    if let Some(name) = input {
        if name.trim().is_empty() || name.chars().count() > 80 || name.chars().any(char::is_control)
        {
            return Err(PortError::InvalidPath(
                "网站名称须为 1–80 个可显示字符。".into(),
            ));
        }
        return Ok(name.trim().to_owned());
    }
    let leaf = root
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or_default();
    let name = if leaf.eq_ignore_ascii_case("public") || leaf.eq_ignore_ascii_case("web") {
        root.parent()
            .and_then(Path::file_name)
            .and_then(|v| v.to_str())
            .unwrap_or(leaf)
    } else {
        leaf
    };
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    Ok(if name.trim().is_empty() {
        "本地网站".into()
    } else {
        name
    })
}

fn protect_docroot<'a>(
    root: &Path,
    protected: impl Iterator<Item = &'a Path>,
) -> Result<(), PortError> {
    for path in protected {
        if php_server::directories_overlap(root, path)? {
            return Err(PortError::InvalidPath(format!(
                "网站根目录与 PHP 安装或 MEnv 目录重叠，请选择独立的网站目录。{}",
                path.display()
            )));
        }
    }
    Ok(())
}

impl LocalServers {
    pub(super) fn running(&self) -> impl Iterator<Item = &PhpServerInfo> {
        self.active.iter().map(|server| &server.info)
    }
    pub(super) fn refresh(&mut self) -> Result<(), PortError> {
        let mut index = 0;
        while index < self.active.len() {
            if self.active[index].process.is_running()? {
                index += 1;
            } else {
                self.active.remove(index);
            }
        }
        Ok(())
    }

    pub(super) fn list(&mut self) -> Result<Vec<PhpServerInfo>, PortError> {
        self.refresh()?;
        Ok(self.active.iter().map(|s| s.info.clone()).collect())
    }

    fn current(&mut self) -> Result<Option<&PhpServerInfo>, PortError> {
        self.refresh()?;
        Ok(self.active.first().map(|s| &s.info))
    }

    pub(super) fn checked_root(
        &self,
        snapshot: &EnvironmentSnapshot,
        docroot: &Path,
        data: &Path,
        client: &Path,
    ) -> Result<PathBuf, PortError> {
        let root = php_server::normalized_docroot(docroot)?;
        let installs = snapshot
            .runtimes
            .iter()
            .filter(|r| r.family == RuntimeFamily::Php)
            .map(|r| r.executable_path.as_str())
            .chain(self.active.iter().map(|s| s.info.executable_path.as_str()))
            .filter_map(|exe| Path::new(exe).parent());
        protect_docroot(&root, [client, data].into_iter().chain(installs))?;
        for op in &snapshot.operations {
            if let Some(pending) = &op.php_cleanup {
                let retired = cxszn_menv_core::windows::php_files::retired_install_directory(
                    pending,
                    &op.plan_id,
                )?;
                protect_docroot(&root, retired.as_deref().into_iter())?;
            }
        }
        Ok(root)
    }

    pub(super) fn start(
        &mut self,
        snapshot: &EnvironmentSnapshot,
        request: &PhpServerStartRequest,
        data: &Path,
        client: &Path,
        server_id: &str,
        mode: StartMode<'_>,
    ) -> Result<PhpServerInfo, ApplicationError> {
        if !matches!(request.host.as_str(), "127.0.0.1" | "localhost") {
            return Err(PortError::InvalidPath("仅允许在本机启动 PHP 服务。".into()).into());
        }
        let runtime = snapshot
            .runtimes
            .iter()
            .find(|r| r.id.as_str() == request.runtime_id)
            .ok_or(ApplicationError::RuntimeNotFound)?;
        if runtime.family != RuntimeFamily::Php {
            return Err(ApplicationError::RuntimeFamilyMismatch);
        }
        if matches!(
            runtime.availability,
            Availability::Unsupported | Availability::InvalidPath | Availability::NotInstalled
        ) || runtime.health == Health::Error
        {
            return Err(
                PortError::InvalidPath("所选 PHP 不可用，请重新扫描并检查版本。".into()).into(),
            );
        }
        self.refresh()?;
        let root = self.checked_root(snapshot, Path::new(&request.docroot), data, client)?;
        let name = site_name(request.name.as_deref(), &root)?;
        let running = request
            .site_id
            .as_ref()
            .and_then(|id| self.running().find(|s| s.site_id.as_ref() == Some(id)));
        let running_id = running.map(|s| s.server_id.as_str());
        let (diagnostic, replacing) = match mode {
            StartMode::Normal => {
                if let Some(other) = running {
                    return Err(PortError::PhpSiteAlreadyRunning {
                        server_id: other.server_id.clone(),
                        label: format!("{}（{}）", other.name, other.endpoint),
                    }
                    .into());
                }
                (false, None)
            }
            StartMode::Diagnostic { expected_server_id } => {
                if request.site_id.is_none() {
                    return Err(PortError::PhpSiteNotFound.into());
                }
                if running_id != expected_server_id || running.is_some_and(|s| s.diagnostic) {
                    return Err(ApplicationError::StateChanged);
                }
                (true, expected_server_id)
            }
        };
        if snapshot
            .php_sites
            .iter()
            .any(|s| s.port == request.port && Some(&s.id) != request.site_id.as_ref())
        {
            return Err(PortError::PhpServerPortInUse(request.port).into());
        }
        let docroot = root.to_string_lossy().into_owned();
        if !request.allow_duplicate {
            if let Some(other) = self.active.iter().find(|s| {
                s.info
                    .uses_php(&request.runtime_id, Path::new(&runtime.executable_path))
                    && s.info.docroot.eq_ignore_ascii_case(&docroot)
            }) {
                return Err(PortError::PhpSiteAlreadyRunning {
                    server_id: other.info.server_id.clone(),
                    label: format!("{}（{}）", other.info.name, other.info.endpoint),
                }
                .into());
            }
        }
        if self
            .running()
            .any(|s| s.port == request.port && Some(s.server_id.as_str()) != replacing)
        {
            return Err(PortError::PhpServerPortInUse(request.port).into());
        }
        let saved = request
            .site_id
            .as_ref()
            .map(|id| {
                snapshot
                    .php_sites
                    .iter()
                    .find(|site| &site.id == id)
                    .ok_or(PortError::PhpSiteNotFound)
            })
            .transpose()?;
        let launch = if let Some(site) = saved {
            website_project::validate_saved(self, snapshot, site, data, client, true, diagnostic)?
        } else {
            website_project::check_public(self, snapshot, &root)?;
            cxszn_menv_core::windows::site_project::resolve_docroot(&root, ".")?;
            website_project::Launch::default()
        };
        if diagnostic && !running.is_some_and(|s| s.port == request.port) {
            php_server::check_port_available(request.port)?;
        }
        if let Some(id) = replacing {
            self.stop(id)?;
        }
        let path = log_path(data, server_id);
        let process = php_server::start_configured(
            Path::new(&runtime.executable_path),
            &root,
            request.port,
            &path,
            launch.ini.as_deref(),
            launch.router.as_deref(),
        );
        if path.is_file() {
            self.logs.insert(server_id.to_owned());
        }
        let process = process?;
        let info = PhpServerInfo {
            server_id: server_id.to_owned(),
            site_id: request.site_id.clone(),
            project: saved.and_then(|s| s.project.clone()),
            diagnostic,
            runtime_id: request.runtime_id.clone(),
            name,
            pid: process.pid(),
            port: request.port,
            executable_path: runtime.executable_path.clone(),
            version: runtime.version.clone().unwrap_or_else(|| "未知版本".into()),
            docroot,
            endpoint: format!("127.0.0.1:{}", request.port),
            log_path: path.to_string_lossy().into_owned(),
        };
        self.active.push(Running {
            info: info.clone(),
            process,
        });
        Ok(info)
    }

    pub(super) fn stop(&mut self, id: &str) -> Result<(), PortError> {
        let index = self
            .active
            .iter()
            .position(|s| s.info.server_id == id)
            .ok_or(PortError::PhpServerNotRunning)?;
        self.active[index].process.stop()?;
        self.active.remove(index);
        Ok(())
    }

    fn endpoint(&mut self, id: &str) -> Result<u16, PortError> {
        self.refresh()?;
        self.active
            .iter()
            .find(|s| s.info.server_id == id)
            .map(|s| s.info.port)
            .ok_or(PortError::PhpServerNotRunning)
    }

    fn read_log(&self, root: &Path, id: &str) -> Result<String, PortError> {
        // The webview can only request a log issued by this desktop session.
        if !self.logs.contains(id) || Uuid::parse_str(id).is_err() {
            return Err(PortError::InvalidPath("找不到该次服务日志。".into()));
        }
        let path = log_path(root, id);
        php_ini::ensure_no_reparse(&path, false)?;
        let file = std::fs::File::open(&path)
            .map_err(|e| PortError::Platform(format!("无法打开服务日志。{e}")))?;
        use std::io::Read;
        let mut text = String::new();
        file.take(8193)
            .read_to_string(&mut text)
            .map_err(|e| PortError::Platform(format!("无法读取服务日志。{e}")))?;
        if text.len() > 8192 {
            return Err(PortError::Platform("服务日志超出读取上限。".into()));
        }
        Ok(text)
    }
}

impl AppState {
    pub(super) fn servers(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, LocalServers>, ApplicationError> {
        self.php_servers
            .lock()
            .map_err(|_| poisoned_lock("PHP servers"))
    }
}

pub(super) fn start_failure(
    error: ApplicationError,
    id: Option<String>,
) -> Envelope<PhpServerInfo> {
    let id = match &error {
        ApplicationError::Port(PortError::PhpSiteAlreadyRunning { server_id, .. }) => {
            Some(server_id.clone())
        }
        _ => id,
    };
    let mut response = Envelope::failure(error);
    if let Some(payload) = &mut response.error {
        payload.server_id = id;
    }
    response
}

#[tauri::command]
pub(super) async fn php_server_start(
    app: tauri::AppHandle,
    request: PhpServerStartRequest,
) -> Envelope<PhpServerInfo> {
    start_request(app, move |servers, snapshot, data, client, id| {
        servers.start(snapshot, &request, data, client, id, StartMode::Normal)
    })
    .await
}

pub(super) async fn start_request(
    app: tauri::AppHandle,
    start: impl FnOnce(
            &mut LocalServers,
            &EnvironmentSnapshot,
            &Path,
            &Path,
            &str,
        ) -> Result<PhpServerInfo, ApplicationError>
        + Send
        + 'static,
) -> Envelope<PhpServerInfo> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut failure_log = None;
        let result = (|| {
            let _lock = acquire_runtime_operation_lock()?;
            let state = app.state::<AppState>();
            let snapshot = state.service.get_environment_state()?;
            let data = current_data_root()?;
            let client = cxszn_menv_core::windows::catalog::client_directory()?;
            let id = Uuid::new_v4().to_string();
            let mut servers = state.servers()?;
            let result = start(&mut servers, &snapshot, &data, &client, &id);
            if result.is_err() && servers.logs.contains(&id) {
                failure_log = Some(id);
            }
            result
        })();
        result
            .map(Envelope::success)
            .unwrap_or_else(|e| start_failure(e, failure_log))
    })
    .await
    .unwrap_or_else(|e| {
        Envelope::failure(PortError::Platform(format!("服务启动任务未完成。{e}")).into())
    })
}

#[tauri::command]
pub(super) async fn php_server_stop(app: tauri::AppHandle, server_id: String) -> Envelope<()> {
    tauri::async_runtime::spawn_blocking(move || {
        let result = (|| {
            let _lock = acquire_runtime_operation_lock()?;
            app.state::<AppState>().servers()?.stop(&server_id)?;
            Ok(())
        })();
        result
            .map(Envelope::success)
            .unwrap_or_else(Envelope::failure)
    })
    .await
    .unwrap_or_else(|e| {
        Envelope::failure(PortError::Platform(format!("停止服务任务未完成。{e}")).into())
    })
}

#[tauri::command]
pub(super) async fn list_php_servers(app: tauri::AppHandle) -> Envelope<Vec<PhpServerInfo>> {
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<AppState>()
            .servers()
            .and_then(|mut s| Ok(s.list()?))
            .map(Envelope::success)
            .unwrap_or_else(Envelope::failure)
    })
    .await
    .unwrap_or_else(|e| {
        Envelope::failure(PortError::Platform(format!("网站状态查询失败。{e}")).into())
    })
}

#[tauri::command]
pub(super) async fn suggest_php_server_port(
    app: tauri::AppHandle,
    exclude_site_id: Option<String>,
) -> Envelope<u16> {
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = app.state::<AppState>().service.get_environment_state()?;
        let reserved = snapshot
            .php_sites
            .iter()
            .filter(|s| Some(&s.id) != exclude_site_id.as_ref())
            .map(|s| s.port);
        Ok::<_, ApplicationError>(php_server::suggest_port_excluding(reserved)?)
    })
    .await
    .unwrap_or_else(|e| Err(PortError::Platform(format!("无法查询可用端口。{e}")).into()))
    .map(Envelope::success)
    .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) fn get_current_php_server(
    state: State<'_, AppState>,
) -> Envelope<Option<PhpServerInfo>> {
    state
        .servers()
        .and_then(|mut s| Ok(s.current()?.cloned()))
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) fn php_server_status(state: State<'_, AppState>, server_id: String) -> Envelope<bool> {
    state
        .servers()
        .and_then(|mut s| {
            s.refresh()?;
            Ok(s.active.iter().any(|site| site.info.server_id == server_id))
        })
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) fn read_php_server_log(
    state: State<'_, AppState>,
    server_id: String,
) -> Envelope<String> {
    state
        .servers()
        .and_then(|s| Ok(s.read_log(&current_data_root()?, &server_id)?))
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) fn open_php_server(state: State<'_, AppState>, server_id: String) -> Envelope<()> {
    state
        .servers()
        .and_then(|mut s| Ok(s.endpoint(&server_id)?))
        .and_then(|port| Ok(web_actions::open_local_service(port)?))
        .map(Envelope::success)
        .unwrap_or_else(Envelope::failure)
}

#[tauri::command]
pub(super) fn choose_php_docroot(window: tauri::Window) -> Envelope<Option<String>> {
    window
        .hwnd()
        .map_err(|e| PortError::Platform(format!("无法获取窗口。{e}")))
        .and_then(|hwnd| web_actions::choose_php_docroot(hwnd.0 as isize))
        .map(Envelope::success)
        .unwrap_or_else(|e| Envelope::failure(e.into()))
}

#[tauri::command]
pub(super) async fn diagnose_web_servers() -> Envelope<Vec<web_diagnostics::WebServerDiagnostic>> {
    tauri::async_runtime::spawn_blocking(web_diagnostics::diagnose_web_servers)
        .await
        .map(Envelope::success)
        .unwrap_or_else(|e| {
            Envelope::failure(PortError::Platform(format!("诊断任务未完成。{e}")).into())
        })
}

#[cfg(test)]
#[path = "web_server_tests.rs"]
mod tests;
