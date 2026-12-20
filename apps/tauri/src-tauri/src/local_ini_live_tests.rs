use super::*;
use cxszn_menv_core::{
    application::{IniSaveOptions, Orchestrator, PhpIniResult},
    domain::{ManualPhpRemoval, OperationStatus, RuntimeFamily, RuntimeId},
    ports::{
        EnvironmentStore, PathLease, PortError, RuntimeProvider, UserPathStore, VerifyPathRequest,
    },
    windows::{
        catalog,
        console::background_command,
        install::{install_php_artifact_for_plan, PhpArtifactInstallSpec},
        php_files::WindowsPhpFileStore,
        php_ini::{ensure_no_reparse, local_path, php_ini_path, publish_ini, version_ini_path},
        SqliteEnvironmentStore, WindowsPhpProvider,
    },
};
use std::collections::BTreeMap;
use std::fs;

pub(super) fn isolated_root(variable: &str) -> PathBuf {
    let path = PathBuf::from(std::env::var_os(variable).unwrap_or_else(|| panic!("{variable}")));
    let root = PathBuf::from(local_path(&path).unwrap());
    ensure_no_reparse(&root, false).unwrap();
    assert!(root.is_dir());
    root
}

pub(super) fn copy_php_tree(source: &Path, destination: &Path) {
    ensure_no_reparse(source, false).unwrap();
    fs::create_dir(destination).unwrap();
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        let target = destination.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_php_tree(&path, &target);
        } else {
            ensure_no_reparse(&path, false).unwrap();
            assert!(kind.is_file());
            fs::copy(path, target).unwrap();
        }
    }
}

pub(super) fn reserve_download(root: &Path, artifact: &str) {
    let marker = root.join(format!("{artifact}.attempted"));
    fs::File::create_new(&marker)
        .unwrap_or_else(|error| panic!("cannot reserve a single download of {artifact}: {error}"));
}

pub(super) fn install_once(root: &Path, artifact: &str, spec: &PhpArtifactInstallSpec) -> PathBuf {
    let exe = spec.managed_directory.join("php.exe");
    ensure_no_reparse(&exe, true).unwrap();
    if !exe.is_file() {
        reserve_download(root, artifact);
        install_php_artifact_for_plan(spec, Some(&Uuid::new_v4().to_string())).unwrap();
    }
    assert!(version_ini_path(&exe).unwrap().is_file());
    exe
}

#[test]
#[ignore = "requires MENV_LIVE_EXTENSIONS=1 and a new isolated MENV_EXTENSION_ROOT"]
fn extension_seed() {
    assert_eq!(std::env::var("MENV_LIVE_EXTENSIONS").as_deref(), Ok("1"));
    let root = isolated_root("MENV_EXTENSION_ROOT");
    let artifact = "php-8.5.11-nts-x64";
    let spec = catalog::create_client_php_install_spec(
        &catalog::embedded_php_catalog().unwrap(),
        artifact,
        &root.join("data"),
        &root.join("client"),
    )
    .unwrap();
    let php = install_once(&root, artifact, &spec);
    let info = cxszn_menv_core::windows::php_extension_probe::probe(&php, None).unwrap();
    assert_eq!(info.version, "8.5.11");
    assert!(info.modules.contains_key("bcmath"));
    assert!(!info.modules.contains_key("sodium"));
    println!(
        "PHP {} / {} / {} / {} built-in modules",
        info.version,
        info.extension_build,
        info.zend_extension_build,
        info.modules.len()
    );
}

// Simulate the user PATH and publish copies of the compiled native launcher.
pub(super) struct IsolatedBin {
    launcher: PathBuf,
    path: Mutex<Vec<String>>,
}

impl IsolatedBin {
    pub(super) fn new() -> Self {
        let launcher =
            PathBuf::from(std::env::var_os("MENV_TEST_LAUNCHER").expect("MENV_TEST_LAUNCHER"));
        assert!(
            launcher.is_absolute() && launcher.ends_with("cxszn-menv.exe") && launcher.is_file()
        );
        Self {
            launcher,
            path: Mutex::default(),
        }
    }
}

impl UserPathStore for IsolatedBin {
    fn read(&self) -> Result<Vec<String>, PortError> {
        Ok(self.path.lock().unwrap().clone())
    }

    fn apply_lease(&self, _: &PathLease) -> Result<(), PortError> {
        unreachable!()
    }

    fn remove_lease(&self, _: &PathLease) -> Result<(), PortError> {
        unreachable!()
    }

    fn sync_php_commands(
        &self,
        bin: &Path,
        before: &BTreeMap<String, PathBuf>,
        after: &BTreeMap<String, PathBuf>,
        _: Option<&str>,
        commit: &mut dyn FnMut(Vec<String>) -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        for (name, target) in before.iter().chain(after) {
            assert!(matches!(
                name.as_str(),
                "php" | "php83" | "php85" | "composer" | "composer83" | "composer85"
            ));
            if let Some(suffix) = name.strip_prefix("composer") {
                let php = format!("php{suffix}");
                assert!(before.get(&php) == Some(target) || after.get(&php) == Some(target));
            }
        }
        // This ini fixture only invokes PHP. Composer publishing is covered by live_composer.
        for name in before
            .keys()
            .filter(|name| name.starts_with("php") && !after.contains_key(*name))
        {
            fs::remove_file(bin.join(format!("{name}.target"))).unwrap();
            fs::remove_file(bin.join(format!("{name}.exe"))).unwrap();
        }
        for (name, target) in after {
            if !name.starts_with("php") {
                continue;
            }
            let launcher = bin.join(format!("{name}.exe"));
            if !launcher.exists() {
                fs::copy(&self.launcher, &launcher).unwrap();
            }
            fs::write(
                launcher.with_extension("target"),
                format!("1\n{}\n", target.display()),
            )
            .unwrap();
        }
        let entries = if after.is_empty() {
            vec![]
        } else {
            vec![bin.to_string_lossy().into_owned()]
        };
        commit(entries.clone())?;
        *self.path.lock().unwrap() = entries;
        Ok(())
    }
}

pub(super) fn assert_php_ini(
    executable: &Path,
    cwd: &Path,
    ini: &Path,
    version: &str,
    memory: &str,
) {
    let output = background_command(executable)
        .current_dir(cwd)
        .env_remove("PHPRC")
        .env_remove("PHP_INI_SCAN_DIR")
        .args([
            "-r",
            "echo php_ini_loaded_file(), '|', PHP_VERSION, '|', ini_get('memory_limit'), '|', (int)extension_loaded('curl'), '|', (int)extension_loaded('mbstring');",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{}: {}",
        executable.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let (loaded, values) = stdout.split_once('|').unwrap();
    assert_eq!(
        fs::canonicalize(loaded).unwrap(),
        fs::canonicalize(ini).unwrap()
    );
    assert_eq!(values, format!("{version}|{memory}|1|1"));
}

fn source(ini: &PhpIniResult) -> Option<BackupSourceBinding> {
    ini.path
        .as_ref()
        .zip(ini.source_sha256.as_ref())
        .map(|(path, sha256)| BackupSourceBinding {
            path: path.clone(),
            sha256: sha256.clone(),
        })
}

#[test]
#[ignore = "requires MENV_LIVE_LOCAL_INI=1, isolated MENV_LOCAL_INI_ROOT and MENV_TEST_LAUNCHER"]
fn live_local_ini() {
    assert_eq!(std::env::var("MENV_LIVE_LOCAL_INI").as_deref(), Ok("1"));
    let root = isolated_root("MENV_LOCAL_INI_ROOT");
    let isolated_path = IsolatedBin::new();
    let catalog = catalog::embedded_php_catalog().unwrap();
    let artifact = "php-8.5.11-nts-x64";
    let spec = catalog::create_client_php_install_spec(
        &catalog,
        artifact,
        &root.join("data"),
        &root.join("client"),
    )
    .unwrap();
    let seed = install_once(&root, artifact, &spec);
    assert!(fs::read_to_string(version_ini_path(&seed).unwrap())
        .unwrap()
        .contains(&format!(
            "extension_dir = \"{}\"",
            seed.with_file_name("ext").display()
        ),));

    let run = root.join(format!("ini-{}", Uuid::new_v4()));
    let client = run.join("client");
    let data = run.join("data");
    let bin = data.join("bin");
    let managed = client.join(r"env\php\8.5.11");
    let external = run.join("php8.5.11");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(managed.parent().unwrap()).unwrap();
    println!("PHP 本地配置验收目录 {}", run.display());
    for installation in [&managed, &external] {
        copy_php_tree(seed.parent().unwrap(), installation);
    }
    let managed_exe = managed.join("php.exe");
    let external_exe = external.join("php.exe");
    let managed_ini = version_ini_path(&managed_exe).unwrap();
    let external_ini = version_ini_path(&external_exe).unwrap();
    let legacy_ini = php_ini_path(&data, &managed_exe).unwrap();
    let legacy_external = php_ini_path(&data, &external_exe).unwrap();
    let store = SqliteEnvironmentStore::new(data.join("state-rust.sqlite3"), None);
    let service = Orchestrator::with_path_store(store.clone(), isolated_path)
        .with_confirmation_store(store.clone())
        .with_shim_directory(bin.clone());
    let ini = WindowsPhpIniBackupStore {
        data_root: data.clone(),
    };
    let files = WindowsPhpFileStore {
        client_dir: client,
        data_root: data.clone(),
    };
    let verify = |path: &Path| {
        let runtime = WindowsPhpProvider
            .verify_path(&VerifyPathRequest {
                family: RuntimeFamily::Php,
                path: path.to_owned(),
            })
            .unwrap();
        assert_eq!(runtime.version.as_deref(), Some("8.5.11"));
        runtime
    };
    let managed_runtime = verify(&managed_exe);
    let external_runtime = verify(&external_exe);
    let managed_id = managed_runtime.id.clone();
    let external_id = external_runtime.id.clone();
    store
        .save(&EnvironmentSnapshot {
            runtimes: vec![managed_runtime],
            ..Default::default()
        })
        .unwrap();
    service.mark_managed_runtime_disabled(&managed_exe).unwrap();
    let install = Uuid::new_v4().to_string();
    service
        .record_install_operation(&managed_exe, &install, &install)
        .unwrap();
    let registration = Uuid::new_v4().to_string();
    service
        .register_verified_runtime_with_operation(external_runtime, &registration, &registration)
        .unwrap();
    let request = |action, id: &RuntimeId| ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(id.clone()),
        target_runtime_id: None,
        idempotency_key: Uuid::new_v4().to_string(),
        actor: "isolated-live-test".into(),
    };
    let read = |id: &RuntimeId| service.read_php_ini(id.as_str(), &ini).unwrap();
    let text = |path: &Path, memory: &str| {
        format!(
        "memory_limit={memory}\r\nextension_dir=\"{}\"\r\nextension=curl\r\nextension=mbstring\r\n",
        path.with_file_name("ext").display(),
    )
    };
    let save = |plan: &ChangePlan, content: &str| {
        service.validate_php_ini_save_plan(plan, &ini).unwrap();
        assert!(matches!(
            service.apply_php_ini_save(plan, None, content, &ini),
            Err(ApplicationError::ConfirmationRequired)
        ));
        let token = service.issue_confirmation_token(plan).unwrap();
        let saved = service
            .apply_php_ini_save(plan, Some(&token), content, &ini)
            .unwrap();
        assert_eq!(
            service
                .apply_php_ini_save(plan, Some(&token), content, &ini)
                .unwrap(),
            saved
        );
        saved
    };
    let activate = |action, id: &RuntimeId| {
        let plan = service.plan_change(request(action, id)).unwrap();
        let token = service.issue_confirmation_token(&plan).unwrap();
        assert_eq!(
            service.apply_change(&plan, Some(&token)).unwrap().status,
            OperationStatus::Succeeded
        );
    };
    let check_commands = |exe: &Path, path: &Path, memory: &str| {
        for command in [exe.to_owned(), bin.join("php.exe"), bin.join("php85.exe")] {
            assert_php_ini(&command, &run, path, "8.5.11", memory);
        }
    };

    let original = read(&managed_id);
    assert_eq!(
        original.path.as_deref().map(Path::new),
        Some(managed_ini.as_path())
    );
    let local_text = text(&managed_exe, "215M");
    let plan = service
        .plan_php_ini_save(
            request(ChangeAction::SaveIni, &managed_id),
            source(&original),
            &local_text,
            &ini,
        )
        .unwrap();
    let saved = save(&plan, &local_text);
    let managed_backup = PathBuf::from(saved.backup_path.unwrap());
    assert_eq!(
        fs::read_to_string(&managed_backup).unwrap(),
        original.content
    );
    activate(ChangeAction::Enable, &managed_id);
    check_commands(&managed_exe, &managed_ini, "215M");

    fs::remove_file(&managed_ini).unwrap();
    let old_text = text(&managed_exe, "231M");
    publish_ini(
        &data,
        &managed_exe,
        Uuid::new_v4().as_u128(),
        None,
        old_text.as_bytes(),
    )
    .unwrap();
    for command in [bin.join("php.exe"), bin.join("php85.exe")] {
        assert_php_ini(&command, &run, &legacy_ini, "8.5.11", "231M");
    }
    let resolve_legacy = |content: &str, expected_local: Option<&str>, expected_legacy: &str| {
        let current = read(&managed_id);
        assert_eq!(
            current.path.as_deref().map(Path::new),
            expected_local.map(|_| managed_ini.as_path())
        );
        assert_eq!(current.content, expected_local.unwrap_or_default());
        let old = current.legacy.as_ref().unwrap();
        assert_eq!(Path::new(&old.path), legacy_ini);
        assert_eq!(old.content, expected_legacy);
        assert!(matches!(
            service.plan_php_ini_save(
                request(ChangeAction::SaveIni, &managed_id),
                source(&current),
                content,
                &ini
            ),
            Err(ApplicationError::StateChanged)
        ));
        let plan = service
            .plan_php_ini_save_with_options(
                request(ChangeAction::SaveIni, &managed_id),
                source(&current),
                content,
                &ini,
                IniSaveOptions {
                    external_confirmed: false,
                    legacy: Some(BackupSourceBinding {
                        path: old.path.clone(),
                        sha256: old.sha256.clone(),
                    }),
                },
            )
            .unwrap();
        let saved = save(&plan, content);
        assert!(!legacy_ini.exists());
        let archive = legacy_ini.with_file_name(format!("php.ini.{}.bak", plan.plan_id));
        assert_eq!(fs::read_to_string(&archive).unwrap(), expected_legacy);
        assert!(read(&managed_id).legacy.is_none());
        (saved.backup_path, archive)
    };
    let (backup, migrated_archive) = resolve_legacy(&old_text, None, &old_text);
    assert!(backup.is_none());
    check_commands(&managed_exe, &managed_ini, "231M");

    let new_old_text = text(&managed_exe, "246M");
    publish_ini(
        &data,
        &managed_exe,
        Uuid::new_v4().as_u128(),
        None,
        new_old_text.as_bytes(),
    )
    .unwrap();
    check_commands(&managed_exe, &managed_ini, "231M");
    let (backup, kept_archive) = resolve_legacy(&old_text, Some(&old_text), &new_old_text);
    assert!(backup.is_none());
    check_commands(&managed_exe, &managed_ini, "231M");
    publish_ini(
        &data,
        &managed_exe,
        Uuid::new_v4().as_u128(),
        None,
        new_old_text.as_bytes(),
    )
    .unwrap();
    let (backup, replaced_archive) = resolve_legacy(&new_old_text, Some(&old_text), &new_old_text);
    let replaced_backup = PathBuf::from(backup.unwrap());
    assert_eq!(fs::read_to_string(&replaced_backup).unwrap(), old_text);
    check_commands(&managed_exe, &managed_ini, "246M");

    let external_original = read(&external_id);
    assert_eq!(
        external_original.path.as_deref().map(Path::new),
        Some(external_ini.as_path())
    );
    fs::remove_file(&external_ini).unwrap();
    let external_text = text(&external_exe, "256M");
    let external_options = IniSaveOptions {
        external_confirmed: true,
        legacy: None,
    };
    let current = read(&external_id);
    assert!(source(&current).is_none() && !external_ini.exists());
    assert!(matches!(
        service.plan_php_ini_save(
            request(ChangeAction::SaveIni, &external_id),
            None,
            &external_text,
            &ini
        ),
        Err(ApplicationError::ConfirmationRequired)
    ));
    let plan = service
        .plan_php_ini_save_with_options(
            request(ChangeAction::SaveIni, &external_id),
            None,
            &external_text,
            &ini,
            external_options.clone(),
        )
        .unwrap();
    assert!(save(&plan, &external_text).backup_path.is_none());
    let updated_external_text = text(&external_exe, "268M");
    let plan = service
        .plan_php_ini_save_with_options(
            request(ChangeAction::SaveIni, &external_id),
            source(&read(&external_id)),
            &updated_external_text,
            &ini,
            external_options,
        )
        .unwrap();
    let external_backup = PathBuf::from(save(&plan, &updated_external_text).backup_path.unwrap());
    assert_eq!(fs::read_to_string(&external_backup).unwrap(), external_text);
    assert!(!legacy_external.exists());
    activate(ChangeAction::Enable, &external_id);
    check_commands(&external_exe, &external_ini, "268M");
    println!(
        "确认托管与第三方 PHP 直接命令和 shim 均加载各自同目录 php.ini，旧配置已按选择退役保留"
    );

    for (id, manual) in [
        (&managed_id, None),
        (&external_id, Some(ManualPhpRemoval::Unregister)),
    ] {
        let request = request(ChangeAction::Uninstall, id);
        let plan = match manual {
            Some(mode) => service.plan_manual_php_removal(request, mode, &files),
            None => service.plan_php_files(request, &files),
        }
        .unwrap();
        assert!(plan.php_files.as_ref().unwrap().backup_paths.is_empty());
        service.validate_php_file_approval(&plan, &files).unwrap();
        assert!(matches!(
            service.apply_php_files(&plan, None, &files),
            Err(ApplicationError::ConfirmationRequired)
        ));
        let token = service.issue_confirmation_token(&plan).unwrap();
        assert_eq!(
            service
                .apply_php_files(&plan, Some(&token), &files)
                .unwrap()
                .status,
            OperationStatus::Succeeded
        );
    }
    assert!(store.load().unwrap().runtimes.is_empty());
    assert!(!managed.exists() && !bin.join("php.exe").exists() && !bin.join("php85.exe").exists());
    assert!(external_exe.is_file() && seed.is_file());
    assert_eq!(
        fs::read_to_string(external_ini).unwrap(),
        updated_external_text
    );
    for (path, content) in [
        (managed_backup, original.content.as_str()),
        (replaced_backup, old_text.as_str()),
        (external_backup, external_text.as_str()),
        (migrated_archive, old_text.as_str()),
        (kept_archive, new_old_text.as_str()),
        (replaced_archive, new_old_text.as_str()),
    ] {
        assert_eq!(fs::read_to_string(path).unwrap(), content);
    }
    println!("确认卸载托管 PHP 与仅移除第三方登记均保留备份，第三方 PHP 与配置保留");
}
