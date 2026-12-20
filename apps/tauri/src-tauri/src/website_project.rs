use super::*;
use crate::web_server::LocalServers;
use cxszn_menv_core::domain::{
    is_blocked_web_port, Ownership, PhpSite, PhpSiteProject, RuntimeFamily, RuntimeRecord,
};
use cxszn_menv_core::ports::PortError;
use cxszn_menv_core::windows::{catalog, php_ini, php_server, site_project, web_actions};
use tauri::Manager;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct InspectionInput {
    project_root: String,
    run_directory: Option<String>,
    runtime_id: Option<String>,
    port: Option<u16>,
    exclude_site_id: Option<String>,
    server_mode: String,
    ini_mode: String,
    ini_path: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Inspection {
    #[serde(flatten)]
    report: site_project::ProjectReport,
    version_ini_path: Option<String>,
    version_ini_exists: bool,
    port_problem: Option<String>,
    ini_problem: Option<String>,
    can_create_project_ini: bool,
}

#[derive(Default)]
pub(super) struct Launch {
    pub ini: Option<PathBuf>,
    pub router: Option<PathBuf>,
}

pub(super) struct ExtensionSelection<'a> {
    pub runtime: &'a RuntimeRecord,
    pub root: PathBuf,
    pub laravel: bool,
    pub ini: Option<PathBuf>,
}

fn invalid(reason: &str) -> PortError {
    PortError::InvalidPath(reason.into())
}

pub(super) fn custom_ini_parent(project: &PhpSiteProject) -> Option<&Path> {
    project
        .ini_path
        .as_deref()
        .and_then(|s| Path::new(s).parent())
}

// The protection works in both directions, including edits while another
// server still uses an older directory or configuration.
pub(super) fn check_public(
    servers: &LocalServers,
    snapshot: &EnvironmentSnapshot,
    root: &Path,
) -> Result<(), PortError> {
    let projects = snapshot
        .php_sites
        .iter()
        .filter_map(|s| s.project.as_ref())
        .chain(servers.running().filter_map(|s| s.project.as_ref()));
    for directory in projects.filter_map(custom_ini_parent) {
        if php_server::contains_directory(root, directory)? {
            return Err(invalid(
                "运行目录会公开网站独立配置，请将 .ini 文件移至网站运行目录之外。",
            ));
        }
    }
    Ok(())
}

fn validate_ini(path: &Path, ignore_ini: bool) -> Result<(), PortError> {
    let message = "无法读取选定的 .ini 文件，请检查本机路径、文件大小及权限。";
    php_ini::local_path(path).map_err(|_| invalid(message))?;
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ini"))
    {
        return Err(invalid("请选择本机 .ini 文件。"));
    }
    php_ini::ensure_no_reparse(path, ignore_ini).map_err(|_| invalid(message))?;
    let meta = if ignore_ini {
        match std::fs::symlink_metadata(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            result => result,
        }
    } else {
        std::fs::File::open(path).and_then(|f| f.metadata())
    }
    .map_err(|_| invalid(message))?;
    if !meta.is_file() || meta.len() > cxszn_menv_core::application::MAX_INI_BYTES as u64 {
        return Err(invalid(message));
    }
    Ok(())
}

pub(super) struct Context<'a> {
    pub(super) servers: &'a LocalServers,
    pub(super) snapshot: &'a EnvironmentSnapshot,
    pub(super) data: &'a Path,
    pub(super) client: &'a Path,
}

impl Context<'_> {
    pub(super) fn ini(
        &self,
        mode: &str,
        custom: Option<&str>,
        version: Option<&Path>,
        root: &Path,
        replacing: Option<&str>,
        ignore_ini: bool,
    ) -> Result<Option<PathBuf>, PortError> {
        let file = match (mode, custom) {
            ("minimal", None) => return Ok(None),
            ("version", None) => {
                let Some(path) = version else {
                    return Err(invalid("请先选择 PHP 安装。"));
                };
                validate_ini(path, ignore_ini).map_err(|_| {
                    invalid("安装目录中没有可读取的 php.ini，请先编辑配置或选择其他配置来源。")
                })?;
                path
            }
            ("custom", Some(value)) => {
                let path = Path::new(value);
                php_ini::local_path(path).map_err(|_| invalid("请选择本机 .ini 文件。"))?;
                let parent = path.parent().ok_or_else(|| invalid("配置文件目录无效。"))?;
                let public = std::iter::once(root)
                    .chain(
                        self.snapshot
                            .php_sites
                            .iter()
                            .filter(|s| Some(s.id.as_str()) != replacing)
                            .map(|s| Path::new(&s.docroot)),
                    )
                    .chain(self.servers.running().map(|s| Path::new(&s.docroot)));
                for directory in public {
                    if php_server::contains_directory(directory, parent)? {
                        return Err(invalid("网站独立配置必须放在所有网站运行目录之外。"));
                    }
                }
                for directory in [self.client, self.data] {
                    if php_server::contains_directory(directory, parent)? {
                        return Err(invalid(
                            "请在客户端和 MEnv 数据目录之外选择独立 .ini 文件。",
                        ));
                    }
                }
                validate_ini(path, ignore_ini)?;
                path
            }
            _ => return Err(invalid("请明确选择网站的 PHP 配置来源及对应 .ini 文件。")),
        };
        Ok((!ignore_ini).then(|| file.to_owned()))
    }

    fn report(
        &self,
        base: &Path,
        run: Option<&str>,
        version: Option<&str>,
        mode: &str,
    ) -> Result<site_project::ProjectReport, PortError> {
        let base = self
            .servers
            .checked_root(self.snapshot, base, self.data, self.client)?;
        let mut report = site_project::inspect(&base, run, version)?;
        check_public(self.servers, self.snapshot, Path::new(&report.docroot))?;
        if wants_laravel(mode, &report.framework) {
            if report.framework != "laravel" || report.laravel_router.is_none() {
                report.blockers.push(
                    "Laravel 开发服务器需要项目内的框架路由文件，请检查 Composer 依赖。".into(),
                );
            }
            if report.entry.as_deref() != Some("index.php") {
                report
                    .blockers
                    .push("Laravel 运行目录中缺少 index.php。".into());
            }
        }
        Ok(report)
    }

    fn inspect(&self, input: &InspectionInput) -> Result<Inspection, PortError> {
        let runtime = input.runtime_id.as_deref().and_then(|id| {
            self.snapshot
                .runtimes
                .iter()
                .find(|r| r.family == RuntimeFamily::Php && r.id.as_str() == id)
        });
        let version_ini = runtime.map(|r| version_config(self.data, r)).transpose()?;
        let report = self.report(
            Path::new(&input.project_root),
            input.run_directory.as_deref(),
            runtime.and_then(|r| r.version.as_deref()),
            &input.server_mode,
        )?;
        let check_ini = |ignore_ini, replacing| {
            self.ini(
                &input.ini_mode,
                input.ini_path.as_deref(),
                version_ini.as_deref(),
                Path::new(&report.docroot),
                replacing,
                ignore_ini,
            )
        };
        let ini_problem = check_ini(false, input.exclude_site_id.as_deref())
            .err()
            .map(message);
        let can_create_project_ini = input.ini_mode == "custom"
            && ini_problem.is_some()
            && input
                .ini_path
                .as_deref()
                .and_then(|path| php_ini::local_path(Path::new(path)).ok())
                .is_some_and(|selected| {
                    php_ini::project_ini_path(
                        Path::new(&report.project_root),
                        &report.run_directory,
                    )
                    .is_ok_and(|target| {
                        target.to_string_lossy().eq_ignore_ascii_case(&selected)
                            && matches!(target.try_exists(), Ok(false))
                            && check_ini(true, None).is_ok()
                    })
                });
        let port_problem = input.port.and_then(|port| {
            if let Some(error) = invalid_port(port) {
                return Some(error);
            }
            if self
                .snapshot
                .php_sites
                .iter()
                .any(|s| s.port == port && Some(&s.id) != input.exclude_site_id.as_ref())
            {
                return Some(format!("端口 {port} 已分配给其他网站。"));
            }
            if input.exclude_site_id.is_some()
                && self
                    .servers
                    .running()
                    .any(|s| s.site_id == input.exclude_site_id && s.port == port)
            {
                return None;
            }
            php_server::check_port_available(port).err().map(message)
        });
        Ok(Inspection {
            report,
            version_ini_exists: version_ini
                .as_deref()
                .is_some_and(|p| validate_ini(p, false).is_ok()),
            version_ini_path: version_ini.map(|p| p.to_string_lossy().into_owned()),
            ini_problem,
            can_create_project_ini,
            port_problem,
        })
    }

    pub(super) fn extension_selection(
        &self,
        input: &InspectionInput,
    ) -> Result<ExtensionSelection<'_>, PortError> {
        let runtime = self
            .snapshot
            .runtimes
            .iter()
            .find(|r| {
                r.family == RuntimeFamily::Php && input.runtime_id.as_deref() == Some(r.id.as_str())
            })
            .ok_or(PortError::PhpSiteBindingUnavailable)?;
        let report = self.report(
            Path::new(&input.project_root),
            input.run_directory.as_deref(),
            runtime.version.as_deref(),
            &input.server_mode,
        )?;
        let version = (input.ini_mode == "version")
            .then(|| version_config(self.data, runtime))
            .transpose()?;
        // An unsaved change to a site's public directory does not make the old one private.
        let ini = self.ini(
            &input.ini_mode,
            input.ini_path.as_deref(),
            version.as_deref(),
            Path::new(&report.docroot),
            None,
            false,
        )?;
        Ok(ExtensionSelection {
            runtime,
            root: report.project_root.into(),
            laravel: report.framework == "laravel",
            ini,
        })
    }
}

pub(super) fn message(error: PortError) -> String {
    match error {
        PortError::InvalidPath(reason) | PortError::Platform(reason) => reason,
        other => other.to_string(),
    }
}

pub(super) fn version_config(data: &Path, runtime: &RuntimeRecord) -> Result<PathBuf, PortError> {
    php_ini::effective_ini_path(
        data,
        Path::new(&runtime.executable_path),
        runtime.ownership == Ownership::Managed,
    )
}

fn wants_laravel(mode: &str, framework: &str) -> bool {
    mode == "laravel" || mode == "auto" && framework == "laravel"
}

fn invalid_port(port: u16) -> Option<String> {
    if is_blocked_web_port(port) {
        Some(format!("浏览器限制访问端口 {port}，请使用推荐端口。"))
    } else if port < 1024 {
        Some("端口应为 1024–65535。".into())
    } else {
        None
    }
}

pub(super) fn validate_saved(
    servers: &LocalServers,
    snapshot: &EnvironmentSnapshot,
    site: &PhpSite,
    data: &Path,
    client: &Path,
    require_ready: bool,
    ignore_ini: bool,
) -> Result<Launch, PortError> {
    if let Some(problem) = invalid_port(site.port) {
        return Err(PortError::InvalidPath(problem));
    }
    let root = Path::new(&site.docroot);
    let Some(project) = &site.project else {
        let root = servers.checked_root(snapshot, root, data, client)?;
        site_project::resolve_docroot(&root, ".")?;
        check_public(servers, snapshot, &root)?;
        return Ok(Launch::default());
    };
    let context = Context {
        servers,
        snapshot,
        data,
        client,
    };
    let report = context.report(
        Path::new(&project.project_root),
        Some(&project.run_directory),
        Some(&site.version),
        &project.server_mode,
    )?;
    if Path::new(&report.docroot) != root || report.framework != project.framework {
        return Err(invalid("项目框架或运行目录已变化，请编辑网站并重新识别。"));
    }
    let version = if project.ini_mode == "version" {
        let runtime = snapshot
            .runtimes
            .iter()
            .find(|r| {
                r.id == site.runtime_id
                    && r.family == RuntimeFamily::Php
                    && r.executable_path
                        .eq_ignore_ascii_case(&site.executable_path)
            })
            .ok_or(PortError::PhpSiteBindingUnavailable)?;
        Some(version_config(data, runtime)?)
    } else {
        None
    };
    let ini = context.ini(
        &project.ini_mode,
        project.ini_path.as_deref(),
        version.as_deref(),
        root,
        Some(&site.id),
        ignore_ini,
    )?;
    if require_ready && !report.blockers.is_empty() {
        return Err(PortError::InvalidPath(report.blockers.join(" ")));
    }
    let router = if wants_laravel(&project.server_mode, &report.framework) {
        report.laravel_router.map(PathBuf::from)
    } else {
        None
    };
    Ok(Launch { ini, router })
}

#[tauri::command]
pub(super) async fn inspect_php_site_project(
    app: tauri::AppHandle,
    input: InspectionInput,
) -> Envelope<Inspection> {
    tauri::async_runtime::spawn_blocking(move || {
        let result: Result<Inspection, ApplicationError> = (|| {
            let state = app.state::<AppState>();
            let snapshot = state.service.get_environment_state()?;
            let mut servers = state.servers()?;
            servers.list()?;
            let context = Context {
                servers: &servers,
                snapshot: &snapshot,
                data: &current_data_root()?,
                client: &catalog::client_directory()?,
            };
            Ok(context.inspect(&input)?)
        })();
        result
            .map(Envelope::success)
            .unwrap_or_else(Envelope::failure)
    })
    .await
    .unwrap_or_else(|_| Envelope::failure(PortError::Platform("项目检查未完成。".into()).into()))
}

#[tauri::command]
pub(super) fn choose_php_site_ini(window: tauri::Window) -> Envelope<Option<String>> {
    window
        .hwnd()
        .map_err(|_| invalid("无法获取窗口。"))
        .and_then(|hwnd| web_actions::choose_php_site_ini(hwnd.0 as isize))
        .map(Envelope::success)
        .unwrap_or_else(|error| Envelope::failure(error.into()))
}

#[cfg(test)]
#[test]
fn inspection_separates_unsafe_input_from_missing_launch_dependencies() {
    use cxszn_menv_core::domain::{Architecture, RuntimeId, RuntimeRecord, RuntimeSource};
    use std::fs;
    let root = std::env::temp_dir().join(format!("project-check-{}", Uuid::new_v4()));
    let base = root.join("shop");
    let client = root.join("client");
    let data = root.join("data");
    let exe = client.join("php").join("php.exe");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::write(&exe, "test executable is never launched").unwrap();
    fs::create_dir_all(base.join("public")).unwrap();
    fs::write(base.join("public/index.php"), "<?php").unwrap();
    fs::write(
        base.join("composer.json"),
        r#"{"require":{"php":"^8.3","laravel/framework":"^13.17"}}"#,
    )
    .unwrap();
    fs::write(base.join(".env"), "test").unwrap();
    let id = RuntimeId::windows_php(exe.to_str().unwrap()).unwrap();
    let snapshot = EnvironmentSnapshot {
        runtimes: vec![RuntimeRecord::discovered(
            id.clone(),
            RuntimeFamily::Php,
            "8.5.11",
            Architecture::X64,
            exe.to_string_lossy().into_owned(),
            RuntimeSource::ManagedCatalog,
        )],
        ..Default::default()
    };
    let servers = LocalServers::default();
    let ctx = Context {
        servers: &servers,
        snapshot: &snapshot,
        data: &data,
        client: &client,
    };
    let mut input: InspectionInput = serde_json::from_value(serde_json::json!({
        "projectRoot": base, "runDirectory": null, "runtimeId": id, "excludeSiteId": null,
        "port": 6000, "serverMode": "auto", "iniMode": "version", "iniPath": null
    }))
    .unwrap();
    let report = serde_json::to_value(ctx.inspect(&input).unwrap()).unwrap();
    assert_eq!(report["framework"], "laravel");
    assert_eq!(report["runDirectory"], "public");
    assert_eq!(report["composerReady"], false);
    assert_eq!(report["phpCompatible"], true);
    assert_eq!(report["versionIniExists"], false);
    assert_eq!(
        report["versionIniPath"],
        exe.with_file_name("php.ini").to_str().unwrap()
    );
    let old = php_ini::php_ini_path(&data, &exe).unwrap();
    fs::create_dir_all(old.parent().unwrap()).unwrap();
    fs::write(&old, "memory_limit=128M").unwrap();
    let managed = ctx.inspect(&input).unwrap();
    assert_eq!(managed.version_ini_path.as_deref(), old.to_str());
    let mut third_party = snapshot.clone();
    third_party.runtimes[0].ownership = cxszn_menv_core::domain::Ownership::Manual;
    let external = Context {
        snapshot: &third_party,
        ..ctx
    };
    assert!(!external.inspect(&input).unwrap().version_ini_exists);
    let original = exe.with_file_name("php.ini");
    fs::write(&original, "memory_limit=192M").unwrap();
    for owner in [&ctx, &external] {
        let current = owner.inspect(&input).unwrap();
        assert_eq!(current.version_ini_path.as_deref(), original.to_str());
        assert!(current.version_ini_exists && current.ini_problem.is_none());
    }
    assert!(report["iniProblem"].is_string());
    assert!(report["portProblem"].as_str().unwrap().contains("6000"));
    assert!(report["blockers"].as_array().unwrap().len() >= 2);
    input.run_directory = Some(".".into());
    assert!(ctx.inspect(&input).is_err());
    input.run_directory = Some("public".into());
    input.port = None;
    input.ini_mode = "custom".into();
    let project_ini = base.join(".cxszn_menv/php.ini");
    input.ini_path = Some(project_ini.to_string_lossy().into_owned());
    let missing = serde_json::to_value(ctx.inspect(&input).unwrap()).unwrap();
    assert!(ctx.extension_selection(&input).is_err());
    assert_eq!(missing["canCreateProjectIni"], true);
    assert!(missing["iniProblem"].is_string());
    assert!(!project_ini.parent().unwrap().exists());
    let prior = EnvironmentSnapshot {
        php_sites: vec![PhpSite {
            id: "existing-site".into(),
            name: "既有网站".into(),
            runtime_id: id.clone(),
            executable_path: exe.to_string_lossy().into_owned(),
            version: "8.5.11".into(),
            docroot: base.to_string_lossy().into_owned(),
            project: None,
            port: 8051,
            binding_removed: false,
            created_at: String::new(),
            updated_at: String::new(),
        }],
        ..snapshot.clone()
    };
    let editing = Context {
        snapshot: &prior,
        ..ctx
    };
    input.exclude_site_id = Some("existing-site".into());
    assert!(!editing.inspect(&input).unwrap().can_create_project_ini);
    fs::create_dir_all(project_ini.parent().unwrap()).unwrap();
    fs::write(&project_ini, "memory_limit=128M").unwrap();
    assert!(editing.extension_selection(&input).is_err());
    let selection = ctx.extension_selection(&input).unwrap();
    assert!(selection.laravel);
    assert_eq!(selection.ini.as_deref(), Some(project_ini.as_path()));
    assert_eq!(selection.root, base);
    fs::remove_file(&project_ini).unwrap();
    fs::remove_dir(project_ini.parent().unwrap()).unwrap();
    input.exclude_site_id = None;
    input.ini_path = Some(base.join("unrelated.ini").to_string_lossy().into_owned());
    assert!(!ctx.inspect(&input).unwrap().can_create_project_ini);
    fs::create_dir(base.join(".cxszn_menv")).unwrap();
    for ini in [base.join("shop.ini"), project_ini] {
        fs::write(&ini, "memory_limit=64M").unwrap();
        input.ini_path = Some(ini.to_string_lossy().into_owned());
        let result = ctx.inspect(&input).unwrap();
        assert!(result.ini_problem.is_none() && result.port_problem.is_none());
        assert!(!result.can_create_project_ini);
        assert!(!result.report.blockers.is_empty());
    }
    let occupied = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    input.port = Some(occupied.local_addr().unwrap().port());
    assert!(ctx.inspect(&input).unwrap().port_problem.is_some());
    drop(occupied);
    fs::create_dir(base.join("public/.cxszn_menv")).unwrap();
    fs::write(base.join("public/.cxszn_menv/php.ini"), "memory_limit=32M").unwrap();
    assert!(matches!(
        ctx.inspect(&input),
        Err(PortError::InvalidPath(message)) if message.contains(".cxszn_menv")
    ));
    fs::remove_dir_all(root).unwrap();
}
