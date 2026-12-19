use super::*;
use cxszn_menv_core::{
    domain::OperationStatus,
    ports::{RuntimeProvider, VerifyPathRequest},
    windows::{catalog, install, SqliteEnvironmentStore, WindowsPhpProvider},
};
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::time::Duration;

fn fetch(site: &PhpServerInfo, expected: &str) {
    let mut stream = TcpStream::connect(&site.endpoint).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with("HTTP/1.") && headers.contains(" 200 "));
    assert_eq!(body, expected);
    println!("HTTP 200 {} -> {body}", site.endpoint);
}

#[test]
#[ignore = "downloads signed PHP 8.5.11 and 8.3.38 once each; requires MENV_LIVE_SAVED_SITES=1"]
fn live_saved_sites_round_trip() {
    assert_eq!(std::env::var("MENV_LIVE_SAVED_SITES").as_deref(), Ok("1"));
    let temp = std::env::temp_dir();
    let root = temp.join(format!("menv-saved-sites-{}", Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    println!("测试目录 {}", root.display());
    let client = root.join("client");
    let data = root.join("profile");
    let open = || {
        let store = SqliteEnvironmentStore::new(data.join("state.sqlite3"), None);
        let service = Orchestrator::new(store.clone()).with_confirmation_store(store.clone());
        (store, service)
    };
    let (store, service) = open();
    let catalog = catalog::embedded_php_catalog().unwrap();
    let key = || Uuid::new_v4().to_string();
    let runtimes = ["8.5.11", "8.3.38"].map(|version| {
        let artifact = format!("php-{version}-nts-x64");
        let spec =
            catalog::create_client_php_install_spec(&catalog, &artifact, &data, &client).unwrap();
        install::install_php_artifact_for_plan(&spec, Some(&key())).unwrap();
        let runtime = WindowsPhpProvider
            .verify_path(&VerifyPathRequest {
                family: RuntimeFamily::Php,
                path: spec.managed_directory.join("php.exe"),
            })
            .unwrap();
        assert_eq!(runtime.version.as_deref(), Some(version));
        println!("已安装并探测 PHP {version}");
        runtime
    });
    store
        .save(&EnvironmentSnapshot {
            runtimes: runtimes.to_vec(),
            ..Default::default()
        })
        .unwrap();

    let listeners =
        ["shop", "api"].map(|name| (name, TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()));
    let [shop_draft, api_draft] = listeners.map(|(name, listener)| {
        let docroot = root.join("projects").join(name).join("public");
        fs::create_dir_all(&docroot).unwrap();
        fs::write(
            docroot.join("index.php"),
            format!("<?php echo '{name}|', PHP_VERSION;"),
        )
        .unwrap();
        PhpSiteDraft {
            project: None,
            id: None,
            runtime_id: runtimes[0].id.clone(),
            name: name.into(),
            docroot: docroot.to_string_lossy().into_owned(),
            port: listener.local_addr().unwrap().port(),
            allow_duplicate: false,
        }
    });
    let plan =
        |service: &Orchestrator<SqliteEnvironmentStore>, servers: &mut LocalServers, draft, id| {
            plan_site(service, servers, draft, id, key(), &data, &client).unwrap()
        };
    let approve = |service: &Orchestrator<SqliteEnvironmentStore>,
                   servers: &mut LocalServers,
                   plan: &ChangePlan| {
        let token = service.issue_confirmation_token(plan).unwrap();
        let receipt = apply_site(service, servers, plan, &token, &data, &client).unwrap();
        assert_eq!(receipt.status, OperationStatus::Succeeded);
    };
    let start = |service: &Orchestrator<SqliteEnvironmentStore>,
                 servers: &mut LocalServers,
                 site_id: &str| {
        let snapshot = service.get_environment_state().unwrap();
        start_saved(
            servers,
            &snapshot,
            site_id,
            &data,
            &client,
            &key(),
            StartMode::Normal,
        )
    };

    let mut servers = LocalServers::default();
    let [shop_site, api_site] = [shop_draft.clone(), api_draft].map(|draft| {
        let create = plan(&service, &mut servers, Some(draft), None);
        let change = create.php_site.as_ref().unwrap();
        assert!(change.server_id.is_none());
        approve(&service, &mut servers, &create);
        change.site.clone()
    });
    assert!(servers.list().unwrap().is_empty());
    for port in [shop_site.port, api_site.port] {
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    }
    drop(servers);
    drop(service);
    drop(store);

    let (store, service) = open();
    let mut servers = LocalServers::default();
    assert_eq!(
        service.get_environment_state().unwrap().php_sites,
        [shop_site.clone(), api_site.clone()]
    );
    assert!(servers.list().unwrap().is_empty());
    println!("仅保存后重新打开 SQLite，两个网站仍在，均未启动");

    let occupied = TcpListener::bind((Ipv4Addr::LOCALHOST, shop_site.port)).unwrap();
    let api = start(&service, &mut servers, &api_site.id).unwrap();
    assert_eq!(api.site_id.as_deref(), Some(api_site.id.as_str()));
    assert_eq!(
        start(&service, &mut servers, &shop_site.id).unwrap_err(),
        ApplicationError::Port(PortError::PhpServerPortInUse(shop_site.port))
    );
    assert_eq!(
        service.get_environment_state().unwrap().php_sites,
        [shop_site.clone(), api_site.clone()]
    );
    assert!(TcpStream::connect(occupied.local_addr().unwrap()).is_ok());
    drop(occupied);
    let shop = start(&service, &mut servers, &shop_site.id).unwrap();
    assert_eq!(shop.site_id.as_deref(), Some(shop_site.id.as_str()));
    assert_eq!(servers.list().unwrap().len(), 2);
    assert_ne!(shop.server_id, api.server_id);
    fetch(&shop, "shop|8.5.11");
    fetch(&api, "api|8.5.11");
    println!("端口冲突保留网站配置，端口释放后两个网站独立响应");

    let edit = PhpSiteDraft {
        id: Some(shop_site.id.clone()),
        runtime_id: runtimes[1].id.clone(),
        ..shop_draft
    };
    let plan_edit =
        |servers: &mut LocalServers| plan(&service, servers, Some(edit.clone()), edit.id.clone());
    let stale = plan_edit(&mut servers);
    assert_eq!(
        stale.php_site.as_ref().unwrap().server_id.as_deref(),
        Some(shop.server_id.as_str())
    );
    let token = service.issue_confirmation_token(&stale).unwrap();
    let mut wrong_token = token.clone();
    wrong_token.value = key();
    assert_eq!(
        apply_site(&service, &mut servers, &stale, &wrong_token, &data, &client).unwrap_err(),
        ApplicationError::ConfirmationInvalid
    );
    fetch(&shop, "shop|8.5.11");

    servers.stop(&shop.server_id).unwrap();
    let shop = start(&service, &mut servers, &shop_site.id).unwrap();
    assert!(apply_site(&service, &mut servers, &stale, &token, &data, &client).is_err());
    assert_eq!(
        service.get_environment_state().unwrap().php_sites,
        [shop_site.clone(), api_site.clone()]
    );
    fetch(&shop, "shop|8.5.11");
    let update = plan_edit(&mut servers);
    assert_eq!(
        update.php_site.as_ref().unwrap().server_id.as_deref(),
        Some(shop.server_id.as_str())
    );
    approve(&service, &mut servers, &update);
    fetch(&shop, "shop|8.5.11");
    assert!(servers
        .list()
        .unwrap()
        .iter()
        .any(|site| site.server_id == shop.server_id));
    println!("无效审批和旧进程计划均被拒绝，保存新版本时原进程继续运行");

    servers.stop(&shop.server_id).unwrap();
    assert!(TcpStream::connect(&shop.endpoint).is_err());
    let updated = &update.php_site.as_ref().unwrap().site;
    assert_eq!(
        service.get_environment_state().unwrap().php_sites,
        [updated.clone(), api_site.clone()]
    );
    let shop = start(&service, &mut servers, &shop_site.id).unwrap();
    assert_eq!(shop.version, "8.3.38");
    fetch(&shop, "shop|8.3.38");
    fetch(&api, "api|8.5.11");
    println!("停止保留网站配置，重启后仅商城使用 PHP 8.3.38");

    let remove = plan(&service, &mut servers, None, Some(shop_site.id.clone()));
    assert_eq!(
        remove.php_site.as_ref().unwrap().server_id.as_deref(),
        Some(shop.server_id.as_str())
    );
    approve(&service, &mut servers, &remove);
    assert!(TcpStream::connect(&shop.endpoint).is_err());
    let running = servers.list().unwrap();
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].server_id, api.server_id);
    fetch(&api, "api|8.5.11");
    for name in ["shop", "api"] {
        assert_eq!(
            fs::read_to_string(root.join("projects").join(name).join("public/index.php")).unwrap(),
            format!("<?php echo '{name}|', PHP_VERSION;")
        );
    }

    drop(servers);
    assert!(TcpStream::connect(&api.endpoint).is_err());
    drop(service);
    drop(store);
    let (_, reopened) = open();
    assert_eq!(
        reopened.get_environment_state().unwrap().php_sites,
        [api_site]
    );
    drop(reopened);
    println!("移除只停止目标网站并保留项目文件，退出回收其余服务，再打开仍可读到保留的配置");

    let resolved = fs::canonicalize(&root).unwrap();
    assert_eq!(
        resolved.parent(),
        Some(fs::canonicalize(temp).unwrap().as_path())
    );
    fs::remove_dir_all(resolved).unwrap();
}
