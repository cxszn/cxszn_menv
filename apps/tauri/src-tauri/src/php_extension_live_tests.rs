use crate::local_ini_live_tests::{copy_php_tree, isolated_root, reserve_download};
use crate::WindowsPhpIniBackupStore;
use cxszn_menv_core::{
    application::{
        ApplicationError, BackupSourceBinding, ChangeAction, ChangePlan, ChangeRequest,
        IniSaveOptions, Orchestrator,
    },
    domain::{
        Activation, Availability, EnvironmentSnapshot, OperationStatus, Ownership,
        PhpExtensionAction, PhpExtensionMigrationAction, RuntimeFamily, RuntimeId, RuntimeRecord,
    },
    ports::{EnvironmentStore, PhpUpgradeStore, RuntimeProvider, VerifyPathRequest},
    windows::{
        php_extension_catalog::list_php_extensions,
        php_extension_probe::probe,
        php_extensions::{extension_options, WindowsPhpExtensionStore},
        php_ini::{ensure_no_reparse, version_ini_path},
        php_upgrade::WindowsPhpUpgradeStore,
        SqliteEnvironmentStore, WindowsPhpProvider,
    },
};
use std::{fs, path::Path};
use uuid::Uuid;

type Service = Orchestrator<SqliteEnvironmentStore>;

fn request(action: ChangeAction, id: &RuntimeId, target: Option<RuntimeId>) -> ChangeRequest {
    ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(id.clone()),
        target_runtime_id: target,
        actor: "isolated-extension-live-test".into(),
        idempotency_key: Uuid::new_v4().to_string(),
    }
}

pub(super) fn verify(executable: &Path, version: &str) -> RuntimeRecord {
    ensure_no_reparse(executable, false).unwrap();
    let runtime = WindowsPhpProvider
        .verify_path(&VerifyPathRequest {
            family: RuntimeFamily::Php,
            path: executable.to_owned(),
        })
        .unwrap();
    assert_eq!(runtime.version.as_deref(), Some(version));
    runtime
}

fn assert_loaded(executable: &Path, php: &str, apcu: Option<&str>) {
    let ini = version_ini_path(executable).unwrap();
    let loaded = probe(executable, Some(&ini)).unwrap();
    assert_eq!(loaded.version, php);
    assert!(!loaded.had_startup_diagnostics);
    assert_eq!(loaded.modules.get("apcu").map(String::as_str), apcu);
}

fn assert_owned(service: &Service, id: &RuntimeId, version: &str, artifact: &str, upgrade: bool) {
    let runtime = service.php_extension_runtime(id).unwrap().0;
    let build = probe(Path::new(&runtime.executable_path), None).unwrap();
    let option = extension_options(&runtime, &build)
        .unwrap()
        .into_iter()
        .find(|o| o.name == "apcu")
        .unwrap();
    assert_eq!(option.installed.as_deref(), Some(version));
    assert_eq!(option.installed_artifact_id.as_deref(), Some(artifact));
    assert_eq!(option.can_upgrade, upgrade);
    assert!(option.reason.is_none());
}

fn save_ini(
    service: &Service,
    ini: &WindowsPhpIniBackupStore,
    id: &RuntimeId,
    content: &str,
    external: bool,
) {
    let current = service.read_php_ini(id.as_str(), ini).unwrap();
    let source = current
        .path
        .as_ref()
        .zip(current.source_sha256.as_ref())
        .map(|(path, sha256)| BackupSourceBinding {
            path: path.clone(),
            sha256: sha256.clone(),
        });
    let plan = service
        .plan_php_ini_save_with_options(
            request(ChangeAction::SaveIni, id, None),
            source,
            content,
            ini,
            IniSaveOptions {
                external_confirmed: external,
                legacy: None,
            },
        )
        .unwrap();
    service.validate_php_ini_save_plan(&plan, ini).unwrap();
    assert!(matches!(
        service.apply_php_ini_save(&plan, None, content, ini),
        Err(ApplicationError::ConfirmationRequired)
    ));
    let token = service.issue_confirmation_token(&plan).unwrap();
    let saved = service
        .apply_php_ini_save(&plan, Some(&token), content, ini)
        .unwrap();
    if current.path.is_some() {
        assert_eq!(
            fs::read(saved.backup_path.as_ref().unwrap()).unwrap(),
            current.content.as_bytes()
        );
    }
    assert_eq!(fs::read(&saved.path).unwrap(), content.as_bytes());
    assert_eq!(
        service
            .apply_php_ini_save(&plan, Some(&token), content, ini)
            .unwrap(),
        saved
    );
}

pub(super) fn apply_extension(
    service: &Service,
    files: &WindowsPhpExtensionStore,
    id: &RuntimeId,
    action: PhpExtensionAction,
    artifact: &str,
    external: bool,
) -> ChangePlan {
    let plan = service
        .plan_php_extension(
            request(ChangeAction::ManagePhpExtension, id, None),
            action,
            artifact,
            external,
            files,
        )
        .unwrap();
    service
        .validate_php_extension_approval(&plan, files)
        .unwrap();
    assert!(matches!(
        service.apply_php_extension(&plan, None, files),
        Err(ApplicationError::ConfirmationRequired)
    ));
    let token = service.issue_confirmation_token(&plan).unwrap();
    let receipt = service
        .apply_php_extension(&plan, Some(&token), files)
        .unwrap();
    assert_eq!(receipt.status, OperationStatus::Succeeded);
    assert_eq!(
        service
            .apply_php_extension(&plan, Some(&token), files)
            .unwrap(),
        receipt
    );
    plan
}

#[test]
#[ignore = "requires MENV_LIVE_EXTENSIONS=1 and isolated MENV_EXTENSION_ROOT with journaled PHP 8.5.11"]
fn live_extensions() {
    assert_eq!(std::env::var("MENV_LIVE_EXTENSIONS").as_deref(), Ok("1"));
    let root = isolated_root("MENV_EXTENSION_ROOT");
    let client = root.join("client");
    let data = root.join("data");
    let old_exe = client.join(r"env\php\8.5.11\php.exe");
    let next_exe = client.join(r"env\php\8.5.14\php.exe");
    let manual_dir = root.join(r"manual\php\8.5.11");
    let manual_exe = manual_dir.join("php.exe");
    for path in [&client, &data] {
        ensure_no_reparse(path, false).unwrap();
        assert!(path.is_dir());
    }
    ensure_no_reparse(&next_exe, true).unwrap();
    ensure_no_reparse(&manual_dir, true).unwrap();
    let mut old = verify(&old_exe, "8.5.11");
    old.ownership = Ownership::Managed;
    old.availability = Availability::Managed;
    old.activation = Activation::Disabled;
    let files = WindowsPhpExtensionStore {
        client_dir: client.clone(),
        data_root: data.clone(),
    };
    let upgrades = WindowsPhpUpgradeStore {
        client_dir: client,
        data_root: data.clone(),
    };
    assert!(PhpUpgradeStore::has_install_journal(&upgrades, &old).unwrap());
    let baseline = probe(&old_exe, None).unwrap();
    assert!(!baseline.had_startup_diagnostics && !baseline.modules.contains_key("apcu"));
    let artifacts = list_php_extensions().unwrap();
    let artifact = |version: &str| {
        artifacts
            .iter()
            .find(|a| {
                a.name == "apcu"
                    && a.version == version
                    && a.matches("8.5.11", "nts", "x64", "vs17")
            })
            .unwrap()
    };
    let previous = artifact("5.1.27");
    let latest = artifact("5.1.28");
    let dll = old_exe.with_file_name("ext").join(&latest.dll_name);
    let receipt = dll.with_file_name(format!(".{}.menv", latest.dll_name));
    assert!(
        !dll.exists() && !receipt.exists(),
        "restore the isolated source before retrying"
    );
    assert_loaded(&old_exe, "8.5.11", None);
    let reused = next_exe.is_file();
    let mut runtimes = vec![old];
    if reused {
        let mut next = verify(&next_exe, "8.5.14");
        next.ownership = Ownership::Managed;
        next.availability = Availability::Managed;
        next.activation = Activation::Disabled;
        assert!(PhpUpgradeStore::has_install_journal(&upgrades, &next).unwrap());
        assert_loaded(&next_exe, "8.5.14", Some("5.1.28"));
        runtimes.push(next);
    } else {
        assert!(!next_exe.parent().unwrap().exists());
        assert!(!root.join("php-8.5.14-nts-x64.attempted").exists());
    }

    let run = data.join(format!("extensions-live-{}", Uuid::new_v4()));
    fs::create_dir(&run).unwrap();
    let db = SqliteEnvironmentStore::new(run.join("state.sqlite3"), None);
    db.save(&EnvironmentSnapshot {
        runtimes,
        ..Default::default()
    })
    .unwrap();
    // Keep PHP disabled: the fail-closed PATH port must never be called by this test.
    let service = Orchestrator::new(db.clone()).with_confirmation_store(db.clone());
    let old_id = RuntimeId::windows_php(old_exe.to_str().unwrap()).unwrap();
    let ini = WindowsPhpIniBackupStore { data_root: data };
    let original = service.read_php_ini(old_id.as_str(), &ini).unwrap();
    assert!(original.legacy.is_none() && !original.truncated);
    assert_eq!(
        fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
        original.content.as_bytes()
    );
    println!(
        "extension live evidence: {} (PHP target reused: {reused})",
        run.display()
    );

    if !manual_dir.exists() {
        fs::create_dir_all(manual_dir.parent().unwrap()).unwrap();
        copy_php_tree(old_exe.parent().unwrap(), &manual_dir);
    }
    let manual = verify(&manual_exe, "8.5.11");
    let manual_id = manual.id.clone();
    service.register_verified_runtime(manual).unwrap();
    assert!(matches!(
        service.plan_php_extension(
            request(ChangeAction::ManagePhpExtension, &manual_id, None),
            PhpExtensionAction::Install,
            &previous.artifact_id,
            false,
            &files,
        ),
        Err(ApplicationError::ConfirmationRequired)
    ));
    let manual_ini = format!(
        "; isolated manual PHP extension test\r\nextension_dir=\"{}\"\r\n",
        manual_dir.join("ext").display()
    );
    save_ini(&service, &ini, &manual_id, &manual_ini, true);
    let unknown = manual_dir.join("ext").join(&latest.dll_name);
    assert!(!unknown.exists());
    fs::write(&unknown, b"unmanaged same-name extension").unwrap();
    let unknown_error = service
        .plan_php_extension(
            request(ChangeAction::ManagePhpExtension, &manual_id, None),
            PhpExtensionAction::Install,
            &previous.artifact_id,
            true,
            &files,
        )
        .unwrap_err();
    assert!(unknown_error.to_string().contains("同名 DLL"));
    assert_eq!(
        fs::read(&unknown).unwrap(),
        b"unmanaged same-name extension"
    );
    fs::remove_file(&unknown).unwrap();
    let manual_plan = apply_extension(
        &service,
        &files,
        &manual_id,
        PhpExtensionAction::Install,
        &previous.artifact_id,
        true,
    );
    assert!(manual_plan.php_extension.as_ref().unwrap().manual);
    assert_owned(&service, &manual_id, "5.1.27", &previous.artifact_id, true);
    assert_loaded(&manual_exe, "8.5.11", None);
    save_ini(
        &service,
        &ini,
        &manual_id,
        &format!("{manual_ini}extension={}\r\n", latest.dll_name),
        true,
    );
    assert_loaded(&manual_exe, "8.5.11", Some("5.1.27"));
    save_ini(&service, &ini, &manual_id, &manual_ini, true);
    apply_extension(
        &service,
        &files,
        &manual_id,
        PhpExtensionAction::Uninstall,
        &previous.artifact_id,
        true,
    );
    assert!(!unknown.exists() && manual_exe.is_file());
    assert_eq!(
        service
            .php_extension_runtime(&manual_id)
            .unwrap()
            .0
            .ownership,
        Ownership::Manual
    );

    apply_extension(
        &service,
        &files,
        &old_id,
        PhpExtensionAction::Install,
        &previous.artifact_id,
        false,
    );
    assert!(dll.is_file() && receipt.is_file());
    assert_owned(&service, &old_id, "5.1.27", &previous.artifact_id, true);
    assert!(service
        .read_php_ini(old_id.as_str(), &ini)
        .unwrap()
        .extensions
        .contains(&latest.dll_name));
    assert_loaded(&old_exe, "8.5.11", None);
    let previous_dll = fs::read(&dll).unwrap();
    let upgraded = apply_extension(
        &service,
        &files,
        &old_id,
        PhpExtensionAction::Upgrade,
        &latest.artifact_id,
        false,
    );
    assert_eq!(
        upgraded
            .php_extension
            .as_ref()
            .unwrap()
            .previous_version
            .as_deref(),
        Some("5.1.27")
    );
    assert_owned(&service, &old_id, "5.1.28", &latest.artifact_id, false);
    assert_ne!(fs::read(&dll).unwrap(), previous_dll);
    assert_loaded(&old_exe, "8.5.11", None);
    let enabled = format!(
        "{}\r\n; isolated live extension\r\nextension={}\r\n",
        original.content, latest.dll_name
    );
    save_ini(&service, &ini, &old_id, &enabled, false);
    assert_loaded(&old_exe, "8.5.11", Some("5.1.28"));
    let owned_dll = fs::read(&dll).unwrap();
    let enabled_error = service
        .plan_php_extension(
            request(ChangeAction::ManagePhpExtension, &old_id, None),
            PhpExtensionAction::Uninstall,
            &latest.artifact_id,
            false,
            &files,
        )
        .unwrap_err();
    assert!(enabled_error.to_string().contains("停用 apcu"));
    assert_eq!(fs::read(&dll).unwrap(), owned_dll);
    assert_eq!(
        fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
        enabled.as_bytes()
    );

    let apply_upgrade = |plan: &ChangePlan| {
        service
            .validate_php_upgrade_approval(plan, &upgrades)
            .unwrap();
        let token = service.issue_confirmation_token(plan).unwrap();
        let receipt = service
            .apply_php_upgrade(plan, Some(&token), &upgrades)
            .unwrap();
        assert_eq!(receipt.status, OperationStatus::Succeeded);
        assert_eq!(
            service
                .apply_php_upgrade(plan, Some(&token), &upgrades)
                .unwrap(),
            receipt
        );
    };
    let upgrade = service
        .plan_php_upgrade(
            request(ChangeAction::Upgrade, &old_id, None),
            Some("php-8.5.14-nts-x64"),
            Some("8.5.14"),
            &upgrades,
        )
        .unwrap();
    let binding = upgrade.php_upgrade.as_ref().unwrap();
    assert_eq!(binding.target_exists, reused);
    assert!(binding.extension_migrations.iter().any(|m| {
        m.dll_name == latest.dll_name
            && m.artifact_id.as_deref() == Some(latest.artifact_id.as_str())
            && m.enabled
            && m.action
                == if reused {
                    PhpExtensionMigrationAction::ReuseTarget
                } else {
                    PhpExtensionMigrationAction::Migrate
                }
    }));
    if !reused {
        reserve_download(&root, "php-8.5.14-nts-x64");
    }
    apply_upgrade(&upgrade);
    assert_loaded(&next_exe, "8.5.14", Some("5.1.28"));
    assert_loaded(&old_exe, "8.5.11", Some("5.1.28"));
    let next_dll = next_exe.with_file_name("ext").join(&latest.dll_name);
    assert_eq!(fs::read(&next_dll).unwrap(), owned_dll);
    let next_ini = fs::read(version_ini_path(&next_exe).unwrap()).unwrap();
    assert!(!String::from_utf8_lossy(&next_ini).contains("8.5.11"));
    assert_eq!(
        fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
        enabled.as_bytes()
    );
    let next_id = RuntimeId::windows_php(next_exe.to_str().unwrap()).unwrap();
    assert_owned(&service, &next_id, "5.1.28", &latest.artifact_id, false);
    let rollback = service
        .plan_php_upgrade(
            request(ChangeAction::Rollback, &next_id, Some(old_id.clone())),
            None,
            None,
            &upgrades,
        )
        .unwrap();
    assert!(rollback.php_upgrade.as_ref().unwrap().target_exists);
    apply_upgrade(&rollback);
    assert_loaded(&old_exe, "8.5.11", Some("5.1.28"));
    assert_loaded(&next_exe, "8.5.14", Some("5.1.28"));
    assert_eq!(fs::read(&dll).unwrap(), owned_dll);
    assert_eq!(
        fs::read(version_ini_path(&next_exe).unwrap()).unwrap(),
        next_ini
    );

    save_ini(&service, &ini, &old_id, &original.content, false);
    assert_loaded(&old_exe, "8.5.11", None);
    apply_extension(
        &service,
        &files,
        &old_id,
        PhpExtensionAction::Uninstall,
        &latest.artifact_id,
        false,
    );
    assert!(!dll.exists() && !receipt.exists());
    assert_eq!(
        fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
        original.content.as_bytes()
    );
    assert!(old_exe.is_file() && next_exe.is_file() && manual_exe.is_file());
    assert_eq!(fs::read(&next_dll).unwrap(), owned_dll);
    let snapshot = db.load().unwrap();
    assert_eq!(snapshot.runtimes.len(), 3);
    assert!(snapshot
        .runtimes
        .iter()
        .all(|r| r.activation == Activation::Disabled));
    assert!(!snapshot.path_lease.enabled && snapshot.path_lease.entries.is_empty());
    assert!(snapshot.path_lease.php_commands.is_empty());
    println!("verified signed APCu lifecycle, manual confirmation, unknown-file refusal, PHP 8.5.11 -> 8.5.14 migration and rollback; source restored, target retained");
}
