use super::*;
use crate::local_ini_live_tests::{copy_php_tree, isolated_root};
use cxszn_menv_core::{
    domain::{
        Architecture, OperationStatus, PhpSiteProject, RuntimeId, RuntimeRecord, RuntimeSource,
    },
    windows::{php, SqliteEnvironmentStore},
};
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

fn write_fixture(path: &Path, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create_new(path)
        .unwrap()
        .write_all(content.as_ref())
        .unwrap();
}

fn fetch(site: &PhpServerInfo, route: &str) -> String {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, site.port));
    assert_eq!(site.endpoint, address.to_string());
    let timeout = Duration::from_secs(5);
    let mut stream = TcpStream::connect_timeout(&address, timeout).unwrap();
    stream.set_read_timeout(Some(timeout)).unwrap();
    write!(
        stream,
        "GET {route} HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (headers, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(
        headers.lines().next().unwrap().contains(" 200 "),
        "{address}{route}: {response}"
    );
    body.to_owned()
}

fn assert_php(site: &PhpServerInfo, route: &str, label: &str, config: Option<(&Path, &str)>) {
    let body = fetch(site, route);
    let (actual, loaded_ini) = body.rsplit_once('|').unwrap();
    let limit = config.map_or("minimal", |(_, limit)| limit);
    assert_eq!(actual, format!("{label}|8.5.11|{route}|{limit}"));
    if let Some((ini, _)) = config {
        assert_eq!(
            fs::canonicalize(loaded_ini).unwrap(),
            fs::canonicalize(ini).unwrap()
        );
    } else {
        assert_eq!(loaded_ini, "");
    }
}

#[test]
#[ignore = "requires MENV_LIVE_SITE_PROJECT=1, MENV_SITE_TEST_ROOT with router.php, and PHP 8.5.11 under MENV_LOCAL_INI_ROOT"]
fn live_site_projects() {
    assert_eq!(std::env::var("MENV_LIVE_SITE_PROJECT").as_deref(), Ok("1"));
    let root = isolated_root("MENV_SITE_TEST_ROOT");
    let router_source = root.join("router.php");
    php_ini::ensure_no_reparse(&router_source, false).unwrap();
    let router = fs::read(&router_source).unwrap();
    assert!(router.starts_with(b"<?php"));

    let fixture = isolated_root("MENV_LOCAL_INI_ROOT");
    let key = || Uuid::new_v4().to_string();
    let run = root.join(format!("sites-{}", key()));
    fs::create_dir(&run).unwrap();
    println!("网站项目测试目录 {}", run.display());
    let data = run.join("data");
    let client = run.join("client");
    let version_dir = client.join(r"env\php\8.5.11");
    fs::create_dir_all(version_dir.parent().unwrap()).unwrap();
    copy_php_tree(&fixture.join(r"client\env\php\8.5.11"), &version_dir);
    let executable = version_dir.join("php.exe");
    php::verify_site_version(&executable, "8.5.11").unwrap();
    let path = executable.to_str().unwrap();
    let runtime = RuntimeRecord::discovered(
        RuntimeId::windows_php(path).unwrap(),
        RuntimeFamily::Php,
        "8.5.11",
        Architecture::X64,
        path,
        RuntimeSource::ManagedCatalog,
    );
    let db = data.join(format!("site-projects-{}.sqlite3", key()));
    let open = || {
        let store = SqliteEnvironmentStore::new(&db, None);
        let service = Orchestrator::new(store.clone()).with_confirmation_store(store.clone());
        (store, service)
    };
    let (store, service) = open();
    store
        .save(&EnvironmentSnapshot {
            runtimes: vec![runtime.clone()],
            ..Default::default()
        })
        .unwrap();

    let laravel = run.join("laravel");
    let plain = run.join("plain");
    let legacy = run.join("legacy");
    let laravel_ini = run.join("config/laravel.ini");
    let plain_ini = run.join("config/plain.ini");
    let version_ini = php_ini::version_ini_path(&executable).unwrap();
    let router_copy =
        laravel.join("vendor/laravel/framework/src/Illuminate/Foundation/resources/server.php");
    let index = |label| {
        format!(
            "<?php $ini = php_ini_loaded_file(); echo '{label}|', PHP_VERSION, '|', $_SERVER['REQUEST_URI'], '|', $ini ? ini_get('memory_limit') : 'minimal', '|', $ini;"
        )
    };
    let fixtures: Vec<(PathBuf, Vec<u8>)> = vec![
        (laravel.join("artisan"), b"<?php".to_vec()),
        (laravel.join("bootstrap/app.php"), b"<?php".to_vec()),
        (laravel.join("vendor/autoload.php"), b"<?php".to_vec()),
        (
            laravel.join("composer.json"),
            br#"{"require":{"laravel/framework":"^13.17","php":"^8.3"}}"#.to_vec(),
        ),
        (router_copy, router.clone()),
        (
            laravel.join("public/index.php"),
            index("laravel").into_bytes(),
        ),
        (laravel.join("public/asset.txt"), b"laravel-static".to_vec()),
        (plain.join("public/index.php"), index("plain").into_bytes()),
        (plain.join("web/index.php"), index("plain-web").into_bytes()),
        (legacy.join("index.php"), index("legacy").into_bytes()),
        (laravel_ini.clone(), b"memory_limit=192M\n".to_vec()),
        (plain_ini.clone(), b"memory_limit=224M\n".to_vec()),
    ];
    for (file, contents) in &fixtures {
        write_fixture(file, contents);
    }
    let version_contents = b"memory_limit=320M\n";
    let default_ini = fs::read(&version_ini).unwrap();
    php_ini::publish_version_ini(
        &executable,
        Uuid::new_v4().as_u128(),
        Some(&default_ini),
        version_contents,
    )
    .unwrap();
    assert_eq!(fs::read(&version_ini).unwrap(), version_contents);

    let listeners = [(); 3].map(|()| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap());
    let ports = listeners
        .each_ref()
        .map(|listener| listener.local_addr().unwrap().port());
    let draft = |name: &str, docroot: &Path, port, project| PhpSiteDraft {
        id: None,
        runtime_id: runtime.id.clone(),
        name: name.into(),
        docroot: docroot.to_str().unwrap().into(),
        project,
        port,
        allow_duplicate: false,
    };
    let project = |root: &Path, framework: &str, server_mode: &str, ini: &Path| PhpSiteProject {
        project_root: root.to_str().unwrap().into(),
        run_directory: "public".into(),
        framework: framework.into(),
        server_mode: server_mode.into(),
        ini_mode: "custom".into(),
        ini_path: Some(ini.to_str().unwrap().into()),
    };
    let laravel_draft = draft(
        "Laravel",
        &laravel.join("public"),
        ports[0],
        Some(project(&laravel, "laravel", "auto", &laravel_ini)),
    );
    let mut plain_draft = draft(
        "PHP",
        &plain.join("public"),
        ports[1],
        Some(project(&plain, "php", "php", &plain_ini)),
    );
    let legacy_draft = draft("旧记录", &legacy, ports[2], None);
    let plan = |service: &Orchestrator<SqliteEnvironmentStore>,
                servers: &mut LocalServers,
                draft: PhpSiteDraft| {
        let id = draft.id.clone();
        plan_site(service, servers, Some(draft), id, key(), &data, &client)
    };
    let save = |service: &Orchestrator<SqliteEnvironmentStore>,
                servers: &mut LocalServers,
                draft: PhpSiteDraft,
                expected_server_id: Option<&str>| {
        let planned = plan(service, servers, draft).unwrap();
        let change = planned.php_site.as_ref().unwrap();
        assert_eq!(change.server_id.as_deref(), expected_server_id);
        let token = service.issue_confirmation_token(&planned).unwrap();
        let receipt = apply_site(service, servers, &planned, &token, &data, &client).unwrap();
        assert_eq!(receipt.status, OperationStatus::Succeeded);
        change.site.clone()
    };
    drop(listeners);

    let mut servers = LocalServers::default();
    for port in [80, 6667] {
        let invalid = PhpSiteDraft {
            port,
            ..plain_draft.clone()
        };
        assert!(matches!(
            plan(&service, &mut servers, invalid),
            Err(ApplicationError::Port(PortError::InvalidPath(_)))
        ));
    }
    let mut invalid = plain_draft.clone();
    invalid.project.as_mut().unwrap().run_directory = "../laravel/public".into();
    invalid.docroot = laravel_draft.docroot.clone();
    assert!(matches!(
        plan(&service, &mut servers, invalid),
        Err(ApplicationError::Port(PortError::InvalidPath(_)))
    ));
    assert!(service
        .get_environment_state()
        .unwrap()
        .php_sites
        .is_empty());
    let [laravel_site, plain_site, legacy_site] =
        [laravel_draft, plain_draft.clone(), legacy_draft]
            .map(|draft| save(&service, &mut servers, draft, None));
    assert!(servers.list().unwrap().is_empty());
    drop(service);
    drop(store);

    let (_, service) = open();
    let snapshot = service.get_environment_state().unwrap();
    assert_eq!(
        snapshot.php_sites,
        [
            laravel_site.clone(),
            plain_site.clone(),
            legacy_site.clone()
        ]
    );
    assert!(snapshot.php_sites[2].project.is_none());
    let mut servers = LocalServers::default();
    let start = |servers: &mut LocalServers, id: &str| {
        let snapshot = service.get_environment_state().unwrap();
        let server = start_saved(
            servers,
            &snapshot,
            id,
            &data,
            &client,
            &key(),
            StartMode::Normal,
        )
        .unwrap_or_else(|error| panic!("启动网站 {id}：{error}"));
        assert_eq!(server.site_id.as_deref(), Some(id));
        assert!(!server.diagnostic);
        server
    };
    let laravel = start(&mut servers, &laravel_site.id);
    let plain_server = start(&mut servers, &plain_site.id);
    let legacy = start(&mut servers, &legacy_site.id);
    assert_eq!(servers.list().unwrap().len(), 3);
    assert_php(
        &laravel,
        "/releases/1.2",
        "laravel",
        Some((&laravel_ini, "192M")),
    );
    assert_eq!(fetch(&laravel, "/asset.txt"), "laravel-static");
    assert_php(&plain_server, "/", "plain", Some((&plain_ini, "224M")));
    assert_php(&legacy, "/", "legacy", None);
    println!("重开 SQLite 后，测试路由及静态文件可访问，三个网站均加载预期配置");

    let diagnose = |servers: &mut LocalServers,
                    snapshot: &EnvironmentSnapshot,
                    expected_server_id: Option<&str>| {
        start_saved(
            servers,
            snapshot,
            &laravel_site.id,
            &data,
            &client,
            &key(),
            StartMode::Diagnostic { expected_server_id },
        )
    };
    for stale in [None, Some(plain_server.server_id.as_str())] {
        assert_eq!(
            diagnose(&mut servers, &snapshot, stale).unwrap_err(),
            ApplicationError::StateChanged
        );
    }
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let mut invalid = snapshot.clone();
    invalid.php_sites[0].port = busy.local_addr().unwrap().port();
    assert!(matches!(
        diagnose(&mut servers, &invalid, Some(&laravel.server_id)),
        Err(ApplicationError::Port(PortError::PhpServerPortInUse(_)))
    ));
    drop(busy);
    assert_php(
        &laravel,
        "/still-running",
        "laravel",
        Some((&laravel_ini, "192M")),
    );

    let temporarily_missing = laravel_ini.with_extension("test-backup");
    fs::rename(&laravel_ini, &temporarily_missing).unwrap();
    let diagnostic = diagnose(&mut servers, &snapshot, Some(&laravel.server_id)).unwrap();
    assert!(diagnostic.diagnostic);
    assert_eq!(diagnostic.project, laravel_site.project);
    assert_ne!(diagnostic.server_id, laravel.server_id);
    assert_eq!(diagnostic.port, laravel.port);
    assert_php(&diagnostic, "/diagnose", "laravel", None);
    assert_eq!(fetch(&diagnostic, "/asset.txt"), "laravel-static");
    assert_eq!(
        diagnose(&mut servers, &snapshot, Some(&laravel.server_id)).unwrap_err(),
        ApplicationError::StateChanged
    );
    assert_eq!(
        diagnose(&mut servers, &snapshot, Some(&diagnostic.server_id)).unwrap_err(),
        ApplicationError::StateChanged
    );
    // Only the live instance changes. A cached site must remain eligible after it exits.
    assert!(site_view(&servers, &laravel_site, &snapshot, &data, &client).can_diagnose);
    assert_php(&diagnostic, "/still-diagnosing", "laravel", None);
    assert_php(&plain_server, "/", "plain", Some((&plain_ini, "224M")));
    assert_php(&legacy, "/", "legacy", None);
    assert_eq!(
        service.get_environment_state().unwrap().php_sites,
        snapshot.php_sites
    );

    servers.stop(&diagnostic.server_id).unwrap();
    assert!(matches!(
        start_saved(
            &mut servers,
            &snapshot,
            &laravel_site.id,
            &data,
            &client,
            &key(),
            StartMode::Normal,
        ),
        Err(ApplicationError::Port(PortError::InvalidPath(_)))
    ));
    let diagnostic = diagnose(&mut servers, &snapshot, None).unwrap();
    assert_php(&diagnostic, "/diagnose-stopped", "laravel", None);
    servers.stop(&diagnostic.server_id).unwrap();
    fs::rename(&temporarily_missing, &laravel_ini).unwrap();
    let laravel = start(&mut servers, &laravel_site.id);
    assert_php(
        &laravel,
        "/normal-restart",
        "laravel",
        Some((&laravel_ini, "192M")),
    );
    println!("诊断与常规重启使用各自的配置，旧实例 ID 失效，其他网站保持运行");

    plain_draft.id = Some(plain_site.id.clone());
    plain_draft.docroot = plain.join("web").to_str().unwrap().into();
    let project = plain_draft.project.as_mut().unwrap();
    project.run_directory = "web".into();
    project.ini_mode = "version".into();
    project.ini_path = None;
    let updated = save(
        &service,
        &mut servers,
        plain_draft.clone(),
        Some(&plain_server.server_id),
    );
    assert_eq!(updated.project.as_ref().unwrap().ini_mode, "version");
    assert_php(&plain_server, "/", "plain", Some((&plain_ini, "224M")));
    servers.stop(&plain_server.server_id).unwrap();
    let plain_server = start(&mut servers, &plain_site.id);
    assert_php(
        &plain_server,
        "/",
        "plain-web",
        Some((&version_ini, "320M")),
    );

    plain_draft.project.as_mut().unwrap().ini_mode = "minimal".into();
    let updated = save(
        &service,
        &mut servers,
        plain_draft,
        Some(&plain_server.server_id),
    );
    assert_eq!(updated.project.as_ref().unwrap().ini_mode, "minimal");
    assert_php(
        &plain_server,
        "/",
        "plain-web",
        Some((&version_ini, "320M")),
    );
    servers.stop(&plain_server.server_id).unwrap();
    let plain_server = start(&mut servers, &plain_site.id);
    assert_php(&plain_server, "/", "plain-web", None);
    assert_php(
        &laravel,
        "/releases/1.2",
        "laravel",
        Some((&laravel_ini, "192M")),
    );
    assert_php(&legacy, "/", "legacy", None);
    println!("三个网站独立响应，运行目录和 PHP 配置在重启后生效");

    drop(servers);
    for port in ports {
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    }
    for (file, expected) in fixtures {
        assert_eq!(fs::read(file).unwrap(), expected);
    }
    assert_eq!(fs::read(router_source).unwrap(), router);
    assert_eq!(fs::read(version_ini).unwrap(), version_contents);
}
