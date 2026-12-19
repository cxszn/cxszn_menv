use super::*;
use crate::local_ini_live_tests::{assert_php_ini, copy_php_tree, isolated_root};
use cxszn_menv_core::{
    application::{BackupSourceBinding, IniSaveOptions, Orchestrator},
    domain::{Activation, OperationStatus},
    ports::{EnvironmentStore, RuntimeProvider, VerifyPathRequest},
    windows::{
        catalog, install, php_ini::version_ini_path, SqliteEnvironmentStore, WindowsPhpProvider,
    },
};
use std::fs;
use std::io::Read;
use std::process::Stdio;

#[test]
#[ignore = "requires MENV_LOCAL_INI_ROOT containing the signed PHP 8.5.11 test fixture"]
fn live_manual_php_removal_preserves_then_deletes_an_isolated_installation() {
    use cxszn_menv_core::windows::console::background_command;
    let fixture = isolated_root("MENV_LOCAL_INI_ROOT");
    let root = fixture.join(format!("menv-manual-{}", Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let data = root.join("profile");
    let files = WindowsPhpFileStore {
        client_dir: root.join("Client"),
        data_root: data.clone(),
    };
    let store = SqliteEnvironmentStore::new(data.join("state.sqlite3"), None);
    let service = Orchestrator::new(store.clone()).with_confirmation_store(store.clone());
    let ini = WindowsPhpIniBackupStore {
        data_root: data.clone(),
    };
    let external = root.join(r"App\Env\php\php8.5.11");
    fs::create_dir_all(external.parent().unwrap()).unwrap();
    copy_php_tree(&fixture.join(r"client\env\php\8.5.11"), &external);
    let sibling = external.with_file_name("php8.5.110");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("keep.txt"), "keep").unwrap();
    let executable = external.join("php.exe");
    let runtime = WindowsPhpProvider
        .verify_path(&VerifyPathRequest {
            family: RuntimeFamily::Php,
            path: executable.clone(),
        })
        .unwrap();
    assert_eq!(runtime.version.as_deref(), Some("8.5.11"));
    let request = |action| ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(runtime.id.clone()),
        target_runtime_id: None,
        idempotency_key: Uuid::new_v4().to_string(),
        actor: "test".into(),
    };
    let mut worker = background_command(&executable)
        .args(["-n", "-r", "echo 'ready'; fgets(STDIN);"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ready = [0; 5];
    worker
        .stdout
        .take()
        .unwrap()
        .read_exact(&mut ready)
        .unwrap();
    assert_eq!(&ready, b"ready");
    for mode in [
        ManualPhpRemoval::Unregister,
        ManualPhpRemoval::DeleteDirectory,
    ] {
        let registration = Uuid::new_v4().to_string();
        service
            .register_verified_runtime_with_operation(runtime.clone(), &registration, &registration)
            .unwrap();
        let text = "memory_limit=215M\r\n";
        let current = service.read_php_ini(runtime.id.as_str(), &ini).unwrap();
        let save = service
            .plan_php_ini_save_with_options(
                request(ChangeAction::SaveIni),
                Some(BackupSourceBinding {
                    path: current.path.unwrap(),
                    sha256: current.source_sha256.unwrap(),
                }),
                text,
                &ini,
                IniSaveOptions {
                    external_confirmed: true,
                    legacy: None,
                },
            )
            .unwrap();
        let token = service.issue_confirmation_token(&save).unwrap();
        let saved = service
            .apply_php_ini_save(&save, Some(&token), text, &ini)
            .unwrap();
        let mut backup = service
            .plan_change(request(ChangeAction::BackupIni))
            .unwrap();
        service
            .bind_php_ini_backup_source(&mut backup, &ini)
            .unwrap();
        let token = service.issue_confirmation_token(&backup).unwrap();
        let backup = service
            .apply_php_ini_backup(&backup, Some(&token), &ini)
            .unwrap();
        let plan = service
            .plan_manual_php_removal(request(ChangeAction::Uninstall), mode, &files)
            .unwrap();
        let effect = plan.php_files.as_ref().unwrap();
        assert!(effect.backup_paths.is_empty());
        let processes = effect.processes.as_ref().unwrap();
        match mode {
            ManualPhpRemoval::Unregister => {
                assert!(processes.is_empty() && effect.ini_path.is_none());
            }
            ManualPhpRemoval::DeleteDirectory => {
                assert_eq!(effect.ini_path.as_ref(), Some(&saved.path));
                assert_eq!(processes.len(), 1);
                assert_eq!(processes[0].pid, worker.id());
            }
        }
        service.validate_php_file_approval(&plan, &files).unwrap();
        assert!(service.apply_php_files(&plan, None, &files).is_err());
        assert!(worker.try_wait().unwrap().is_none() && executable.is_file());
        let token = service.issue_confirmation_token(&plan).unwrap();
        let receipt = service
            .apply_php_files(&plan, Some(&token), &files)
            .unwrap();
        assert_eq!(receipt.status, OperationStatus::Succeeded);
        assert_eq!(
            service
                .apply_php_files(&plan, Some(&token), &files)
                .unwrap(),
            receipt
        );
        assert!(store.load().unwrap().runtimes.is_empty());
        let keep = mode == ManualPhpRemoval::Unregister;
        assert_eq!(Path::new(&saved.path).is_file(), keep);
        assert_eq!(fs::read_to_string(&backup.backup_path).unwrap(), text);
        assert_eq!(worker.try_wait().unwrap().is_none(), keep);
        assert_eq!(external.exists(), keep);
        assert_eq!(executable.is_file(), keep);
        assert_eq!(fs::read(sibling.join("keep.txt")).unwrap(), b"keep");
        println!("{mode:?} PHP 8.5.11 NTS: process, installation and local php.ini preserved={keep}, backup and sibling intact");
    }
    fs::remove_dir_all(root).unwrap();
}

// Uses unique directories and the fail-closed PATH port. No user registry writes.
#[test]
#[ignore = "requires MENV_RUN_LIVE_WINDOWS_INSTALL=1 and the signed PHP 8.5.11 fixture in MENV_LOCAL_INI_ROOT"]
fn live_client_install_and_legacy_migration_then_uninstall() {
    assert_eq!(
        std::env::var("MENV_RUN_LIVE_WINDOWS_INSTALL").as_deref(),
        Ok("1")
    );
    let fixture = isolated_root("MENV_LOCAL_INI_ROOT");
    let root = fixture.join(format!("menv-files-{}", Uuid::new_v4()));
    let data_root = root.join("profile");
    let client_dir = root.join("client");
    fs::create_dir_all(&data_root).unwrap();
    fs::create_dir(&client_dir).unwrap();
    let files = WindowsPhpFileStore {
        client_dir: client_dir.clone(),
        data_root: data_root.clone(),
    };
    let ini = WindowsPhpIniBackupStore {
        data_root: data_root.clone(),
    };
    let store = SqliteEnvironmentStore::new(data_root.join("state.sqlite3"), None);
    let service = Orchestrator::new(store.clone()).with_confirmation_store(store.clone());
    let catalog = catalog::embedded_php_catalog().unwrap();
    let artifact = "php-8.5.11-nts-x64";
    let client =
        catalog::create_client_php_install_spec(&catalog, artifact, &data_root, &client_dir)
            .unwrap();
    assert_eq!(client.managed_directory, client_dir.join(r"env\php\8.5.11"));
    let legacy = catalog::create_php_install_spec(&catalog, artifact, &data_root).unwrap();
    let request = |action, id: &RuntimeId| ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(id.clone()),
        target_runtime_id: None,
        idempotency_key: Uuid::new_v4().to_string(),
        actor: "test".into(),
    };
    let apply = |action, runtime_id: &RuntimeId| {
        let plan = service
            .plan_php_files(request(action, runtime_id), &files)
            .unwrap();
        service.validate_php_file_approval(&plan, &files).unwrap();
        let token = service.issue_confirmation_token(&plan).unwrap();
        let receipt = service
            .apply_php_files(&plan, Some(&token), &files)
            .unwrap();
        assert_eq!(receipt.status, OperationStatus::Succeeded);
        assert_eq!(
            service
                .apply_php_files(&plan, Some(&token), &files)
                .unwrap(),
            receipt
        );
    };
    for (spec, migrate) in [(&client, false), (&legacy, true)] {
        let plan = Uuid::new_v4().to_string();
        fs::create_dir_all(spec.managed_directory.parent().unwrap()).unwrap();
        copy_php_tree(
            &fixture.join(r"client\env\php\8.5.11"),
            &spec.managed_directory,
        );
        let executable = spec.managed_directory.join("php.exe");
        let runtime = WindowsPhpProvider
            .verify_path(&VerifyPathRequest {
                family: RuntimeFamily::Php,
                path: executable.clone(),
            })
            .unwrap();
        assert_eq!(runtime.version.as_deref(), Some("8.5.11"));
        let mut snapshot = store.load().unwrap();
        let original_id = runtime.id.clone();
        snapshot.runtimes.push(runtime);
        store.save(&snapshot).unwrap();
        service.mark_managed_runtime_disabled(&executable).unwrap();
        service
            .record_install_operation(&executable, &plan, &plan)
            .unwrap();
        install::append_install_journal_for_plan(spec, "registered", None, Some(&plan)).unwrap();
        let content = format!(
            "memory_limit=210M\r\nextension_dir=\"{}\"\r\nextension=php_curl.dll\r\nextension=mbstring\r\n",
            spec.managed_directory.join("ext").display()
        );
        let current = service.read_php_ini(original_id.as_str(), &ini).unwrap();
        let edit = service
            .plan_php_ini_save(
                request(ChangeAction::SaveIni, &original_id),
                Some(BackupSourceBinding {
                    path: current.path.unwrap(),
                    sha256: current.source_sha256.unwrap(),
                }),
                &content,
                &ini,
            )
            .unwrap();
        let token = service.issue_confirmation_token(&edit).unwrap();
        let saved = service
            .apply_php_ini_save(&edit, Some(&token), &content, &ini)
            .unwrap();
        let mut backup = service
            .plan_change(request(ChangeAction::BackupIni, &original_id))
            .unwrap();
        service
            .bind_php_ini_backup_source(&mut backup, &ini)
            .unwrap();
        let token = service.issue_confirmation_token(&backup).unwrap();
        let backup = service
            .apply_php_ini_backup(&backup, Some(&token), &ini)
            .unwrap();
        if migrate {
            apply(ChangeAction::Migrate, &original_id);
            assert!(!spec.managed_directory.exists() && !Path::new(&saved.path).exists());
        }
        let runtime = store.load().unwrap().runtimes.remove(0);
        let exe = client.managed_directory.join("php.exe");
        assert_eq!(Path::new(&runtime.executable_path), exe);
        assert_eq!(runtime.activation, Activation::Disabled);
        let config = version_ini_path(&exe).unwrap();
        assert_eq!(fs::read_to_string(&backup.backup_path).unwrap(), content);
        assert_php_ini(&exe, &root, &config, "8.5.11", "210M");
        let mut worker = cxszn_menv_core::windows::console::background_command(&exe)
            .args(["-n", "-r", "echo 'ready'; fgets(STDIN);"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = [0u8; 5];
        worker
            .stdout
            .take()
            .unwrap()
            .read_exact(&mut ready)
            .unwrap();
        assert_eq!(&ready, b"ready");
        let removal = service
            .plan_php_files(request(ChangeAction::Uninstall, &runtime.id), &files)
            .unwrap();
        let running = removal
            .php_files
            .as_ref()
            .unwrap()
            .processes
            .as_ref()
            .unwrap();
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].pid, worker.id());
        assert!(service.apply_php_files(&removal, None, &files).is_err());
        service
            .validate_php_file_approval(&removal, &files)
            .unwrap();
        let token = service.issue_confirmation_token(&removal).unwrap();
        assert!(worker.try_wait().unwrap().is_none());
        let receipt = service
            .apply_php_files(&removal, Some(&token), &files)
            .unwrap();
        assert!(worker.try_wait().unwrap().is_some());
        assert_eq!(receipt.status, OperationStatus::Succeeded);
        assert_eq!(
            service
                .apply_php_files(&removal, Some(&token), &files)
                .unwrap(),
            receipt
        );
        println!(
            "verified live PHP 8.5.11 stayed running until confirmation and exited before removal"
        );
        assert!(store.load().unwrap().runtimes.is_empty());
        assert!(!client.managed_directory.exists() && !config.exists());
        assert_eq!(fs::read_to_string(&backup.backup_path).unwrap(), content);
        assert!(!spec.journal_path.as_ref().unwrap().exists());
        println!(
            "verified PHP 8.5.11, local php.ini, extensions, retained backup and removal: {} -> {}",
            spec.managed_directory.display(),
            client.managed_directory.display()
        );
    }
    fs::remove_dir_all(root).unwrap();
}
