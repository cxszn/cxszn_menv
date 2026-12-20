use super::*;
use crate::local_ini_live_tests::{copy_php_tree, isolated_root};
use crate::php_extension_live_tests::{apply_extension, verify};
use cxszn_menv_core::{
    application::Orchestrator,
    ports::EnvironmentStore,
    windows::{php_extensions::WindowsPhpExtensionStore, php_server, SqliteEnvironmentStore},
};
use serde_json::json;
use std::fs;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::time::Duration;

#[test]
#[ignore = "requires MENV_LIVE_EXTENSIONS=1 and the isolated PHP 8.5.14 upgrade target"]
fn website_extensions() {
    assert_eq!(std::env::var("MENV_LIVE_EXTENSIONS").as_deref(), Ok("1"));
    let fixtures = isolated_root("MENV_EXTENSION_ROOT");
    let root = fixtures.join(format!("website-{}", Uuid::new_v4()));
    let project = root.join("示例 网站");
    let public = project.join("public");
    let client = root.join("client");
    let data = root.join("data");
    for dir in [&client, &data, &public] {
        fs::create_dir_all(dir).unwrap();
    }
    let php = root.join("php");
    copy_php_tree(&fixtures.join(r"client\env\php\8.5.14"), &php);
    let exe = php.join("php.exe");
    let ext = php.join("ext");
    let version_ini = php.join("php.ini");
    let base = format!(
        "extension_dir=\"{}\"\r\nextension=sodium\r\n",
        ext.display()
    );
    fs::write(&version_ini, &base).unwrap();
    let runtime = verify(&exe, "8.5.14");
    let id = &runtime.id;
    let db = SqliteEnvironmentStore::new(data.join("sites.sqlite3"), None);
    let service = Orchestrator::new(db.clone()).with_confirmation_store(db.clone());
    db.save(&EnvironmentSnapshot {
        runtimes: vec![runtime.clone()],
        ..Default::default()
    })
    .unwrap();
    let files = WindowsPhpExtensionStore {
        client_dir: client.clone(),
        data_root: data.clone(),
    };
    let initial = inventory(&runtime, &data, Some(version_ini.clone()), false).unwrap();
    assert!(initial.built_in.contains_key("bcmath") && initial.loaded.is_none());
    assert!(initial.bundled.contains(&"sodium".to_owned()));
    let option = |name: &str| initial.options.iter().find(|o| o.name == name).unwrap();
    assert!(option("imagick").artifact_id.is_some());
    let memcached = option("memcached");
    assert!(
        memcached.artifact_id.is_none() && memcached.reason.as_deref().unwrap().contains("运行库")
    );
    let mut installed = Vec::new();
    for name in ["redis", "xdebug", "igbinary", "mongodb", "yaml"] {
        let option = initial
            .options
            .iter()
            .find(|item| item.name == name)
            .unwrap();
        assert!(option.reason.is_none(), "{name}: {:?}", option.reason);
        let artifact = option.artifact_id.as_deref().unwrap();
        apply_extension(
            &service,
            &files,
            id,
            PhpExtensionAction::Install,
            artifact,
            true,
        );
        println!("verified installation and isolated load: {artifact}");
        installed.push(artifact);
    }
    assert!(!ext.join("libzstd.dll").exists() && !php.join("libzstd.dll").exists());
    let check = inventory(&runtime, &data, Some(version_ini.clone()), true).unwrap();
    let loaded = check.loaded.unwrap();
    assert!(loaded.contains_key("sodium") && !loaded.contains_key("redis"));
    assert!(
        check
            .options
            .iter()
            .filter(|o| o.installed.is_some())
            .count()
            >= 5
    );
    let custom = project.join(".cxszn_menv/php.ini");
    fs::create_dir(custom.parent().unwrap()).unwrap();
    fs::write(&custom,format!("{base}extension=curl\nextension=fileinfo\nextension=mbstring\nextension=openssl\nextension=pdo_mysql\nextension=redis\nextension=yaml\nzend_extension=php_xdebug.dll\nxdebug.mode=off\n")).unwrap();
    fs::write(project.join("composer.json"),br#"{"require":{"laravel/framework":"^13.0","ext-redis":"^6.0"},"require-dev":{"ext-xdebug":"*","ext-imagick":"*"}} "#).unwrap();
    fs::write(
        project.join("composer.lock"),
        br#"{"packages":[{"name":"test/app","require":{"ext-bcmath":"*","ext-zend-opcache":"*"}}],"packages-dev":[]}"#,
    )
    .unwrap();
    fs::write(project.join("artisan"), "test").unwrap();
    fs::write(public.join("index.php"),"<?php echo PHP_VERSION, '|', (int)extension_loaded('redis'), '|', (int)extension_loaded('sodium'), '|', yaml_parse('check: 42')['check'];").unwrap();
    let snapshot = db.load().unwrap();
    let servers = web_server::LocalServers::default();
    let ctx = website_project::Context {
        servers: &servers,
        snapshot: &snapshot,
        data: &data,
        client: &client,
    };
    let inspect = |mode, path: Option<&Path>| {
        let input = serde_json::from_value(
            json!({"projectRoot":project,"runDirectory":"public","runtimeId":id,
            "serverMode":"php","port":null,"excludeSiteId":null,"iniMode":mode,"iniPath":path}),
        )
        .unwrap();
        let selected = ctx.extension_selection(&input).unwrap();
        serde_json::to_value(check_selection(selected, &data).unwrap()).unwrap()
    };
    let plain = inspect("version", None);
    let custom_result = inspect("custom", Some(&custom));
    assert_eq!(custom_result["iniPath"], json!(custom));
    let rows = custom_result["requirements"].as_array().unwrap();
    assert_eq!(
        rows.iter()
            .filter(|r| r["source"].as_str().unwrap().starts_with("Laravel"))
            .count(),
        13
    );
    assert!(
        rows.iter()
            .filter(|r| r["devOnly"] == false)
            .all(|r| r["status"] == "satisfied"),
        "{custom_result}"
    );
    assert!(rows
        .iter()
        .any(|r| r["extension"] == "imagick" && r["devOnly"] == true && r["status"] == "missing"));
    assert!(plain["requirements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["extension"] == "redis" && r["status"] == "missing"));
    let port = php_server::suggest_port().unwrap();
    let mut server = php_server::start_configured(
        &exe,
        &public,
        port,
        &data.join("logs/php-server/site.log"),
        Some(&custom),
        None,
    )
    .unwrap();
    let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    socket
        .write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut response = String::new();
    socket.read_to_string(&mut response).unwrap();
    server.stop().unwrap();
    assert!(response.starts_with("HTTP/1.0 200 ") || response.starts_with("HTTP/1.1 200 "));
    assert!(response.ends_with("8.5.14|1|1|42"), "{response}");
    assert!(!server.is_running().unwrap());
    println!("Laravel 13/13; version ini missing redis, project ini loads redis + sodium; yaml_parse returned 42; offline website replied 200 on localhost:{port} and stopped");
    for artifact in installed {
        apply_extension(
            &service,
            &files,
            id,
            PhpExtensionAction::Uninstall,
            artifact,
            true,
        );
    }
    assert_eq!(fs::read_to_string(version_ini).unwrap(), base);
}
