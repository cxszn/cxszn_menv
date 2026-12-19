use super::*;
use crate::local_ini_live_tests::{
    assert_php_ini, install_once, isolated_root, reserve_download, IsolatedBin,
};
use cxszn_menv_core::{
    application::Orchestrator,
    domain::{Activation, OperationStatus},
    ports::{EnvironmentStore, RuntimeProvider, VerifyPathRequest},
    windows::{
        console::background_command,
        php_ini::{publish_version_ini, version_ini_path},
        SqliteEnvironmentStore, WindowsPhpProvider,
    },
};
use std::fs;
use std::io::Read;
use std::process::Stdio;

#[test]
#[ignore = "requires MENV_LIVE_PHP_UPGRADE=1, isolated MENV_PHP_UPGRADE_ROOT and MENV_TEST_LAUNCHER"]
fn live_patch_upgrade_and_rollback_with_real_php_commands() {
    assert_eq!(std::env::var("MENV_LIVE_PHP_UPGRADE").as_deref(), Ok("1"));
    let root = isolated_root("MENV_PHP_UPGRADE_ROOT");
    let launcher = IsolatedBin::new();
    let client = root.join("client");
    let data = root.join("data");
    let run = root.join(format!("upgrade-{}", Uuid::new_v4()));
    let bin = run.join("bin");
    fs::create_dir_all(&bin).unwrap();
    println!("PHP 升级与回退验收目录 {}", run.display());
    let db = SqliteEnvironmentStore::new(run.join("state.sqlite3"), None);
    let service = Orchestrator::with_path_store(db.clone(), launcher)
        .with_confirmation_store(db.clone())
        .with_shim_directory(bin.clone());
    let files = WindowsPhpUpgradeStore {
        client_dir: client.clone(),
        data_root: data.clone(),
    };
    let catalog = catalog::embedded_php_catalog().unwrap();
    let old_artifact = "php-8.3.35-nts-x64";
    let next_artifact = "php-8.3.38-nts-x64";
    let spec =
        catalog::create_client_php_install_spec(&catalog, old_artifact, &data, &client).unwrap();
    let old_exe = install_once(&root, old_artifact, &spec);
    let next_exe = client.join(r"env\php\8.3.38\php.exe");
    let verify = |path: &Path| {
        WindowsPhpProvider
            .verify_path(&VerifyPathRequest {
                family: RuntimeFamily::Php,
                path: path.to_owned(),
            })
            .unwrap()
    };
    let source = verify(&old_exe);
    let old = source.id.clone();
    assert_eq!(source.version.as_deref(), Some("8.3.35"));
    let reused = next_exe.is_file();
    let mut runtimes = vec![source];
    if reused {
        assert_eq!(verify(&next_exe).version.as_deref(), Some("8.3.38"));
        runtimes.push(verify(&next_exe));
    }
    db.save(&EnvironmentSnapshot {
        runtimes,
        ..Default::default()
    })
    .unwrap();
    let paths = if reused {
        vec![&old_exe, &next_exe]
    } else {
        vec![&old_exe]
    };
    for executable in paths {
        service.mark_managed_runtime_disabled(executable).unwrap();
        let install_id = Uuid::new_v4().to_string();
        service
            .record_install_operation(executable, &install_id, &install_id)
            .unwrap();
    }
    let original = format!("; keep this comment\r\nmemory_limit=215M\r\nextension_dir=\"{}\"\r\nextension=php_curl.dll\r\nextension=mbstring\r\n", spec.managed_directory.join("ext").display());
    let old_ini = version_ini_path(&old_exe).unwrap();
    let default_ini = fs::read(&old_ini).unwrap();
    publish_version_ini(
        &old_exe,
        Uuid::new_v4().as_u128(),
        Some(&default_ini),
        original.as_bytes(),
    )
    .unwrap();
    let request = |action, id: &RuntimeId, target| ChangeRequest {
        action,
        runtime_id: Some(id.clone()),
        target_runtime_id: target,
        family: RuntimeFamily::Php,
        actor: "test".into(),
        idempotency_key: Uuid::new_v4().to_string(),
    };
    let enable = service
        .plan_change(request(ChangeAction::Enable, &old, None))
        .unwrap();
    let token = service.issue_confirmation_token(&enable).unwrap();
    service.apply_change(&enable, Some(&token)).unwrap();
    let check_commands = |version: &str, executable: &Path| {
        let ini = version_ini_path(executable).unwrap();
        for command in [
            executable.to_owned(),
            bin.join("php.exe"),
            bin.join("php83.exe"),
        ] {
            assert_php_ini(&command, &run, &ini, version, "215M");
        }
        println!("verified direct PHP and both shims -> {version} with curl, mbstring and memory_limit=215M");
    };
    check_commands("8.3.35", &old_exe);
    let mut running = background_command(&old_exe)
        .args(["-n", "-r", "echo 'ready'; fgets(STDIN);"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = [0u8; 5];
    running
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(&ready, b"ready");
    let upgrade = service
        .plan_php_upgrade(
            request(ChangeAction::Upgrade, &old, None),
            Some(next_artifact),
            Some("8.3.38"),
            &files,
        )
        .unwrap();
    let apply = |plan: &ChangePlan| {
        service.validate_php_upgrade_approval(plan, &files).unwrap();
        let token = service.issue_confirmation_token(plan).unwrap();
        let receipt = service
            .apply_php_upgrade(plan, Some(&token), &files)
            .unwrap();
        assert_eq!(receipt.status, OperationStatus::Succeeded);
        assert_eq!(
            service
                .apply_php_upgrade(plan, Some(&token), &files)
                .unwrap(),
            receipt
        );
    };
    let binding = upgrade.php_upgrade.as_ref().unwrap();
    assert_eq!(binding.target_exists, reused);
    let source_ini = if reused {
        version_ini_path(&next_exe).unwrap()
    } else {
        old_ini.clone()
    };
    assert_eq!(
        binding.config_source.as_deref().map(Path::new),
        Some(source_ini.as_path())
    );
    if !reused {
        reserve_download(&root, next_artifact);
    }
    apply(&upgrade);
    check_commands("8.3.38", &next_exe);
    let current = db.load().unwrap();
    let next = current.path_lease.runtime_id.unwrap();
    assert!(running.try_wait().unwrap().is_none());
    let inherited = fs::read_to_string(version_ini_path(&next_exe).unwrap()).unwrap();
    assert!(inherited.contains("; keep this comment") && !inherited.contains("8.3.35"));
    assert_eq!(fs::read_to_string(&old_ini).unwrap(), original);
    let rollback = service
        .plan_php_upgrade(
            request(ChangeAction::Rollback, &next, Some(old.clone())),
            None,
            None,
            &files,
        )
        .unwrap();
    apply(&rollback);
    check_commands("8.3.35", &old_exe);
    assert!(running.try_wait().unwrap().is_none());
    drop(running.stdin.take());
    assert!(running.wait().unwrap().success());
    let final_state = db.load().unwrap();
    assert_eq!(final_state.runtimes.len(), 2);
    assert_eq!(final_state.runtimes[0].activation, Activation::Active);
    assert!(old_exe.is_file() && next_exe.is_file());
    println!("verified original process stayed alive, both PHP versions retained, original configuration unchanged");
}
