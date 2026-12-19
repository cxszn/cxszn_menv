use super::*;
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;

#[test]
fn server_state_rejects_unknown_ids_and_out_of_scope_logs() {
    let mut state = LocalServers::default();
    assert!(state.current().unwrap().is_none());
    assert!(state.endpoint("unknown").is_err());
    assert!(state.stop("unknown").is_err());
    let root = std::env::temp_dir().join(format!("menv-web-{}", Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let id = Uuid::new_v4().to_string();
    let log = log_path(&root, &id);
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(&log, "测试服务启动").unwrap();
    assert!(state.read_log(&root, &id).is_err());
    state.logs.insert(id.clone());
    state.logs.insert(Uuid::new_v4().to_string());
    assert!(state.read_log(&root, "../elsewhere").is_err());
    assert_eq!(state.read_log(&root, &id).unwrap(), "测试服务启动");
    fs::write(&log, vec![b'x'; 8193]).unwrap();
    assert!(state.read_log(&root, &id).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn names_are_optional_but_user_names_must_be_displayable() {
    let root = Path::new(r"C:\Sites\订单服务\PUBLIC");
    assert_eq!(site_name(None, root).unwrap(), "订单服务");
    assert_eq!(
        site_name(None, Path::new(r"C:\my-demo\web")).unwrap(),
        "my-demo"
    );
    assert_eq!(site_name(None, Path::new(r"C:\public")).unwrap(), "public");
    assert_eq!(site_name(Some("  API 测试  "), root).unwrap(), "API 测试");
    for name in ["  ", "api\nspoof", &"网".repeat(81)] {
        assert!(site_name(Some(name), root).is_err());
    }
    let request: PhpServerStartRequest = serde_json::from_value(serde_json::json!({
        "runtimeId":"test", "docroot":root, "host":"localhost", "port":8000
    }))
    .unwrap();
    assert!(!request.allow_duplicate && request.name.is_none());
}

#[test]
fn all_related_sites_block_migration_and_other_versions_cannot_delete_a_site_root() {
    let root = std::env::temp_dir().join(format!("sites-guard-{}", Uuid::new_v4()));
    let executable = root.join(r"php\8.5.11\php.exe");
    let folder = root.join(r"shops\shop\public");
    fs::create_dir_all(&folder).unwrap();
    let site = |name: &str, port| PhpServerInfo {
        project: None,
        diagnostic: false,
        site_id: None,
        name: name.into(),
        server_id: Uuid::new_v4().to_string(),
        pid: 77,
        port,
        runtime_id: "php85".into(),
        version: "8.5.11".into(),
        executable_path: executable.to_string_lossy().into_owned(),
        endpoint: format!("127.0.0.1:{port}"),
        docroot: folder.to_string_lossy().into_owned(),
        log_path: "test".into(),
    };
    let sites = [site("订单", 8000), site("商城", 8001)];
    let draft = cxszn_menv_core::domain::PhpSite {
        project: None,
        id: "new".into(),
        name: "另一网站".into(),
        runtime_id: cxszn_menv_core::domain::RuntimeId::windows_php(&sites[0].executable_path)
            .unwrap(),
        executable_path: sites[0].executable_path.clone(),
        version: "8.5.11".into(),
        docroot: sites[0].docroot.clone(),
        port: 8100,
        binding_removed: false,
        created_at: String::new(),
        updated_at: String::new(),
    };
    assert!(matches!(
        check_live_site_target(&sites, &draft, false),
        Err(PortError::PhpSiteAlreadyRunning { .. })
    ));
    assert!(check_live_site_target(&sites, &draft, true).is_ok());
    let mut occupied = draft;
    occupied.port = 8001;
    assert_eq!(
        check_live_site_target(&sites, &occupied, true),
        Err(PortError::PhpServerPortInUse(8001))
    );
    let err = php_files::check_sites(&sites, "php85", executable.parent().unwrap(), true)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("订单")
            && err.contains("8000")
            && err.contains("商城")
            && err.contains("8001")
    );
    assert!(php_files::check_sites(&sites, "php85", executable.parent().unwrap(), false).is_ok());
    assert!(php_files::check_sites(&sites, "old-id", executable.parent().unwrap(), true).is_err());
    assert!(php_files::check_sites(&sites, "php83", &root.join("shops"), false).is_err());
    assert!(php_files::check_sites(&sites, "php83", &folder.join("8.3.38"), false).is_err());
    assert!(php_files::check_sites(&sites, "php83", &root.join("shops-old"), true).is_ok());
    let plan_id = Uuid::new_v4().to_string();
    let mut removal = cxszn_menv_core::domain::PhpFileChange::install(
        folder.join("php8.5.11").to_string_lossy().into_owned(),
    );
    removal.manual_removal = Some(cxszn_menv_core::domain::ManualPhpRemoval::DeleteDirectory);
    let retired =
        cxszn_menv_core::windows::php_files::retired_install_directory(&removal, &plan_id)
            .unwrap()
            .unwrap();
    assert!(retired.ends_with(format!(".php8.5.11.{plan_id}.retired")));
    assert!(protect_docroot(&folder, [retired.as_path()].into_iter()).is_err());
    assert!(php_files::check_sites(&sites, "php83", &retired, false).is_err());
    removal.manual_removal = Some(cxszn_menv_core::domain::ManualPhpRemoval::Unregister);
    assert!(
        cxszn_menv_core::windows::php_files::retired_install_directory(&removal, &plan_id)
            .unwrap()
            .is_none()
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn protects_the_client_data_and_other_php_installations_when_starting() {
    let base = std::env::temp_dir().join(format!("sites-safe-{}", Uuid::new_v4()));
    let client = base.join("client");
    let data = base.join("data");
    let other = base.join("other-php");
    let web = base.join("web");
    for folder in [&client, &data, &other, &web] {
        fs::create_dir_all(folder).unwrap();
    }
    let roots = [&client, &data, &other];
    for candidate in [&base, &client, &data, &other] {
        assert!(protect_docroot(candidate, roots.iter().map(|p| p.as_path())).is_err());
    }
    assert!(protect_docroot(&web, roots.iter().map(|p| p.as_path())).is_ok());
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn client_cannot_claim_a_saved_site_id_through_legacy_start() {
    let invalid = serde_json::json!({
        "runtimeId":"php85", "docroot":"D:\\Sites\\public", "host":"localhost", "port":8000,
        "siteId":Uuid::new_v4().to_string()
    });
    assert!(serde_json::from_value::<PhpServerStartRequest>(invalid).is_err());
    let untrusted = serde_json::json!({
        "runtimeId":"php85", "docroot":"D:\\Sites\\public", "host":"localhost", "port":8000,
        "project":{"iniPath":"D:\\outside.ini"}
    });
    assert!(serde_json::from_value::<PhpServerStartRequest>(untrusted).is_err());
    let untrusted = serde_json::json!({
        "runtimeId":"php85", "docroot":"D:\\Sites\\public", "host":"localhost", "port":8000,
        "diagnostic": true
    });
    assert!(serde_json::from_value::<PhpServerStartRequest>(untrusted).is_err());
}

#[test]
fn start_failure_includes_only_the_issued_log_id() {
    let conflict = start_failure(
        PortError::PhpSiteAlreadyRunning {
            server_id: "existing".into(),
            label: "网站".into(),
        }
        .into(),
        None,
    );
    let conflict = serde_json::to_value(conflict).unwrap();
    assert_eq!(conflict["error"]["server_id"], "existing");
    assert_eq!(conflict["error"]["code"], "PHP_SITE_ALREADY_RUNNING");
    let failure = start_failure(
        PortError::PhpServerPortInUse(8000).into(),
        Some("session".into()),
    );
    let json = serde_json::to_value(failure).unwrap();
    assert_eq!(json["error"]["server_id"], "session");
    assert_eq!(json["error"]["code"], "PHP_SERVER_PORT_IN_USE");
    assert_eq!(
        serde_json::to_value(Envelope::success(None::<String>)).unwrap()["result"],
        serde_json::Value::Null
    );
    assert_eq!(
        error_payload(&PortError::PhpServerNotRunning.into()).code,
        "PHP_SERVER_NOT_RUNNING"
    );
}

fn fetch(site: &PhpServerInfo, expected: &str) {
    let mut connection = TcpStream::connect(&site.endpoint).unwrap();
    connection
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    connection
        .write_all(
            b"GET /?proof=private-query HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
    let mut response = String::new();
    connection.read_to_string(&mut response).unwrap();
    assert!(
        response.starts_with("HTTP/1.")
            && response.contains(" 200 ")
            && response.ends_with(expected)
    );
    println!("HTTP 200: {} ({}) -> {expected}", site.name, site.endpoint);
}

#[test]
#[ignore = "downloads signed PHP 8.5.11 and 8.3.38 and starts temporary loopback sites"]
fn live_web_server_serves_php_handles_conflict_exit_and_stop() {
    use cxszn_menv_core::ports::{RuntimeProvider, VerifyPathRequest};
    use cxszn_menv_core::windows::{catalog, install, WindowsPhpProvider};
    assert_eq!(std::env::var("MENV_WEB_LIVE").as_deref(), Ok("1"));
    let root = std::env::temp_dir().join(format!("menv-sites-{}", Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let client = root.join("client");
    let data = root.join("profile");
    let catalog = catalog::embedded_php_catalog().unwrap();
    let runtimes = ["php-8.5.11-nts-x64", "php-8.3.38-nts-x64"].map(|artifact| {
        let spec =
            catalog::create_client_php_install_spec(&catalog, artifact, &data, &client).unwrap();
        install::install_php_artifact_for_plan(&spec, Some(&Uuid::new_v4().to_string())).unwrap();
        WindowsPhpProvider
            .verify_path(&VerifyPathRequest {
                family: RuntimeFamily::Php,
                path: spec.managed_directory.join("php.exe"),
            })
            .unwrap()
    });
    let sites = ["商城 后台", "api"].map(|label| {
        let dir = root.join(label).join("public");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("index.php"),
            format!(
                "<?php echo PHP_VERSION, '|{label}|', php_ini_loaded_file() ? 'ini' : 'no-ini';"
            ),
        )
        .unwrap();
        dir
    });
    let mut state = LocalServers::default();
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut request = PhpServerStartRequest {
        site_id: None,
        runtime_id: runtimes[0].id.as_str().to_owned(),
        docroot: sites[0].to_string_lossy().into_owned(),
        host: "0.0.0.0".into(),
        port: busy.local_addr().unwrap().port(),
        name: None,
        allow_duplicate: false,
    };
    let snapshot = EnvironmentSnapshot {
        runtimes: runtimes.to_vec(),
        ..Default::default()
    };
    let launch = |state: &mut LocalServers, req: &PhpServerStartRequest| {
        state.start(
            &snapshot,
            req,
            &data,
            &client,
            &Uuid::new_v4().to_string(),
            StartMode::Normal,
        )
    };
    assert!(launch(&mut state, &request).is_err());
    assert!(state.logs.is_empty());
    request.host = "127.0.0.1".into();
    let err = launch(&mut state, &request).unwrap_err();
    assert!(matches!(
        err,
        ApplicationError::Port(PortError::PhpServerPortInUse(_))
    ));
    let failed_id = state.logs.iter().next().unwrap().clone();
    assert!(state.read_log(&data, &failed_id).unwrap().contains("占用"));
    assert!(state.list().unwrap().is_empty());
    assert!(TcpStream::connect(busy.local_addr().unwrap()).is_ok());
    drop(busy);
    println!("verified non-loopback rejection and occupied port; other listener intact");
    request.port = php_server::suggest_port().unwrap();
    let shop = launch(&mut state, &request).unwrap();
    assert_eq!(shop.name, "商城 后台");
    request.port = php_server::suggest_port().unwrap();
    assert_ne!(request.port, shop.port);
    request.docroot.push_str(r"\.");
    let duplicate = launch(&mut state, &request).unwrap_err();
    assert_eq!(error_payload(&duplicate).code, "PHP_SITE_ALREADY_RUNNING");
    request.allow_duplicate = true;
    let duplicate = launch(&mut state, &request).unwrap();
    state.stop(&duplicate.server_id).unwrap();
    request.allow_duplicate = false;
    request.docroot = sites[1].to_string_lossy().into_owned();
    request.name = Some("订单接口".into());
    request.port = php_server::suggest_port().unwrap();
    let api = launch(&mut state, &request).unwrap();
    assert_ne!(shop.pid, api.pid);
    assert_eq!(shop.executable_path, api.executable_path);
    request.runtime_id = runtimes[1].id.as_str().to_owned();
    request.name = None;
    assert!(matches!(
        launch(&mut state, &request),
        Err(ApplicationError::Port(PortError::PhpServerPortInUse(_)))
    ));
    request.port = php_server::suggest_port().unwrap();
    let legacy = launch(&mut state, &request).unwrap();
    let active = state.list().unwrap();
    assert_eq!(
        active.iter().map(|s| &s.server_id).collect::<Vec<_>>(),
        [&shop.server_id, &api.server_id, &legacy.server_id]
    );
    assert_eq!(state.current().unwrap().unwrap().server_id, shop.server_id);
    assert_eq!(state.endpoint(&api.server_id).unwrap(), api.port);
    assert!(state.stop("not-issued").is_err());
    fetch(&shop, "8.5.11|商城 后台|no-ini");
    fetch(&api, "8.5.11|api|no-ini");
    fetch(&legacy, "8.3.38|api|no-ini");
    let runtime_dir = Path::new(&shop.executable_path).parent().unwrap();
    let message = php_files::check_sites(&active, &shop.runtime_id, runtime_dir, true)
        .unwrap_err()
        .to_string();
    assert!(message.contains(&shop.name) && message.contains(&api.name));
    assert!(!message.contains(&legacy.endpoint));
    assert_ne!(shop.log_path, api.log_path);
    state.stop(&shop.server_id).unwrap();
    assert!(TcpStream::connect(&shop.endpoint).is_err());
    assert!(state.endpoint(&shop.server_id).is_err());
    assert_eq!(state.list().unwrap().len(), 2);
    let stopped = state.read_log(&data, &shop.server_id).unwrap();
    assert!(stopped.contains("已停止") && !stopped.contains("private-query"));
    assert!(!state
        .read_log(&data, &api.server_id)
        .unwrap()
        .contains("已停止"));
    assert!(state.read_log(&data, &failed_id).unwrap().contains("占用"));
    fetch(&api, "8.5.11|api|no-ini");
    // Simulate an exit outside the host's stop command.
    state
        .active
        .iter_mut()
        .find(|s| s.info.server_id == api.server_id)
        .unwrap()
        .process
        .stop()
        .unwrap();
    assert_eq!(state.list().unwrap().len(), 1);
    assert!(TcpStream::connect(&api.endpoint).is_err());
    fetch(&legacy, "8.3.38|api|no-ini");
    request.port = php_server::suggest_port().unwrap();
    request.docroot = sites[0].to_string_lossy().into_owned();
    let restarted = launch(&mut state, &request).unwrap();
    assert!(state.stop(&shop.server_id).is_err());
    fetch(&restarted, "8.3.38|商城 后台|no-ini");
    drop(state);
    assert!(TcpStream::connect(&legacy.endpoint).is_err());
    assert!(TcpStream::connect(&restarted.endpoint).is_err());
    assert!(sites.iter().all(|dir| dir.join("index.php").is_file()));
    println!("verified per-site stop, exit, log isolation, migration warning, stale ID refusal, all owned ports released and project files preserved");
    fs::remove_dir_all(root).unwrap();
}
