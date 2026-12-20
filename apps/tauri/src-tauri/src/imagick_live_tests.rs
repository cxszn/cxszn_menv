use crate::local_ini_live_tests::{copy_php_tree, isolated_root, reserve_download};
use crate::php_extension_live_tests::{apply_extension, verify};
use crate::WindowsPhpIniBackupStore;
use cxszn_menv_core::{
    application::{
        ApplicationError, BackupSourceBinding, ChangeAction, ChangePlan, ChangeRequest,
        IniSaveOptions, Orchestrator,
    },
    domain::{
        Activation, Availability, EnvironmentSnapshot, OperationStatus, Ownership,
        PhpExtensionAction, PhpExtensionMigrationAction, RuntimeFamily, RuntimeId,
    },
    ports::{EnvironmentStore, PhpUpgradeStore},
    windows::{
        php_extension_catalog::{list_php_extensions, PhpExtensionArtifact},
        php_extension_probe::probe,
        php_extensions::{managed_extensions, WindowsPhpExtensionStore},
        php_ini::{ensure_no_reparse, version_ini_path},
        php_upgrade::WindowsPhpUpgradeStore,
        SqliteEnvironmentStore,
    },
};
use std::{collections::BTreeSet, fs, io::Write, path::Path};
use uuid::Uuid;

type Service = Orchestrator<SqliteEnvironmentStore>;
const PHP_TARGET: &str = "php-8.5.14-nts-x64";
const EXTERNAL: &[u8] = b"isolated Imagick live test: preserve external file";

#[test]
#[ignore = "requires the isolated Imagick 8.5.14 target and a built MEnv launcher"]
fn live_imagick_cli_and_site() {
    use cxszn_menv_core::windows::{console::background_command, php_server};
    use std::{
        io::Read,
        net::{Ipv4Addr, TcpStream},
        time::Duration,
    };

    assert_eq!(std::env::var("MENV_LIVE_EXTENSIONS").as_deref(), Ok("1"));
    let root = isolated_root("MENV_EXTENSION_ROOT");
    let source = root.join(r"client\env\php\8.5.14");
    assert!(root.join("data/imagick-live/complete").is_file());
    let launcher = std::path::PathBuf::from(std::env::var_os("MENV_TEST_LAUNCHER").unwrap());
    assert!(launcher.is_absolute() && launcher.ends_with("cxszn-menv.exe"));
    let run = root.join(format!("images-{}", Uuid::new_v4()));
    let site = run.join("example/public");
    let bin = run.join("data/bin");
    fs::create_dir_all(&site).unwrap();
    fs::create_dir_all(&bin).unwrap();
    let php = source.join("php.exe");
    let shim = bin.join("php85.exe");
    fs::copy(&launcher, &shim).unwrap();
    let test_command = |exe: &Path| {
        fs::write(
            shim.with_extension("target"),
            format!("1\n{}\n", exe.display()),
        )
        .unwrap();
        let output = background_command(&shim)
            .current_dir(&site)
            .env("PHP_INI_SCAN_DIR", "")
            .env("MAGICK_CODER_MODULE_PATH", "invalid-test-override")
            .env("MENV_IMAGICK_DIR", "invalid-test-override")
            .args([
                "-r",
                r#"
                if (phpversion('imagick') !== '3.8.1') exit(9);
                foreach (['PNG','JPEG','GIF','WEBP'] as $f) {
                    $a = new Imagick(); $a->newImage(7,4,'navy'); $a->setImageFormat($f);
                    $a->writeImage('image.'.$f); $b = new Imagick('image.'.$f);
                    if ($b->getImageWidth() !== 7 || $b->getImageHeight() !== 4) exit(10);
                }
                echo PHP_VERSION, '/PNG/JPEG/GIF/WEBP';
            "#,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "CLI exit: {:?}",
            output.status.code()
        );
        assert_eq!(output.stdout, b"8.5.14/PNG/JPEG/GIF/WEBP");
    };
    test_command(&php);
    let chinese = run.join("中文 PHP");
    copy_php_tree(&source, &chinese);
    let local_php = chinese.join("php.exe");
    let declaration = r#"extension="${MENV_IMAGICK_DIR}\php_imagick.dll""#;
    fs::write(chinese.join("php.ini"), declaration).unwrap();
    test_command(&local_php);
    let ini = run.join("example/.cxszn_menv/php.ini");
    fs::create_dir(ini.parent().unwrap()).unwrap();
    fs::write(&ini, declaration).unwrap();
    assert!(probe(&local_php, Some(&ini))
        .unwrap()
        .modules
        .contains_key("imagick"));
    let index = site.join("index.php");
    fs::write(
        &index,
        r#"<?php
        if (!extension_loaded('imagick')) { echo 'off'; exit; }
        foreach (['PNG','JPEG','GIF','WEBP'] as $format) {
            $a = new Imagick();
            $a->newImage(4, 3, 'green');
            $a->setImageFormat($format);
            $b = new Imagick();
            $b->readImageBlob($a->getImageBlob());
            if ($b->getImageWidth() !== 4 || $b->getImageHeight() !== 3) { exit; }
            echo $b->getImageFormat(), '/';
        }"#,
    )
    .unwrap();
    let port = php_server::suggest_port().unwrap();
    let start = || {
        php_server::start_configured(
            &local_php,
            &site,
            port,
            &run.join("logs/php-server")
                .join(format!("{}.log", Uuid::new_v4())),
            Some(&ini),
            None,
        )
        .unwrap()
    };
    let request_site = || {
        let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        socket
            .write_all(b"GET / HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
            .unwrap();
        let mut text = String::new();
        socket.read_to_string(&mut text).unwrap();
        assert!(text.lines().next().unwrap().contains(" 200 "));
        text.split_once("\r\n\r\n").unwrap().1.to_owned()
    };
    let mut server = start();
    let formats = "PNG/JPEG/GIF/WEBP/";
    assert_eq!(request_site(), formats);
    fs::write(&ini, "; disabled for restart check").unwrap();
    assert_eq!(request_site(), formats);
    server.stop().unwrap();
    let mut next = start();
    assert_eq!(request_site(), "off");
    next.stop().unwrap();
    assert!(!next.is_running().unwrap());
    // A changed bundle must fail closed, while -n remains available for recovery.
    let unexpected = chinese.join(r"ext\menv-imagick\unowned.txt");
    keep(&unexpected, b"untouched");
    let regular = background_command(&shim).arg("-m").output().unwrap();
    assert!(!regular.status.success());
    let diagnostic = background_command(&shim)
        .args([
            "-n",
            "-r",
            "echo extension_loaded('imagick') ? 'on' : 'off';",
        ])
        .output()
        .unwrap();
    assert!(diagnostic.status.success() && diagnostic.stdout == b"off");
    assert_eq!(fs::read(unexpected).unwrap(), b"untouched");
    println!("8.5.14 + Imagick 3.8.1: php85 PNG/JPEG/GIF/WebP file round-trips on ASCII and Chinese directories; 127.0.0.1:{port} website before config change {formats}, after change {formats}, after restart off. Server closed. Bundle drift refused, php85 -n succeeded.");
}

fn request(action: ChangeAction, id: &RuntimeId, target: Option<RuntimeId>) -> ChangeRequest {
    ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(id.clone()),
        target_runtime_id: target,
        actor: "isolated-imagick-live-test".into(),
        idempotency_key: Uuid::new_v4().to_string(),
    }
}

fn keep(path: &Path, content: &[u8]) {
    ensure_no_reparse(path, true).unwrap();
    match fs::File::create_new(path) {
        Ok(mut file) => {
            file.write_all(content).unwrap();
            file.sync_all().unwrap();
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => panic!("cannot record {}: {error}", path.display()),
    }
    assert_eq!(fs::read(path).unwrap(), content, "{}", path.display());
}

fn core(name: &str) -> bool {
    name.starts_with("CORE_RL_") && name.ends_with(".dll")
}

fn assert_layout(executable: &Path, artifact: &PhpExtensionArtifact, installed: bool) {
    let root = executable.parent().unwrap();
    let private = root.join(r"ext\menv-imagick");
    let libraries: BTreeSet<_> = fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.to_ascii_lowercase().contains("core_rl_"))
        .collect();
    if !installed {
        assert!(!private.exists());
        assert!(libraries.is_empty());
        assert!(fs::read_dir(root.join("ext")).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("imagick")
        }));
        return;
    }
    assert_eq!(artifact.runtime_files.len(), 169);
    let expected_libraries: BTreeSet<_> = artifact
        .runtime_files
        .iter()
        .filter(|file| core(&file.name))
        .map(|file| file.name.clone())
        .collect();
    assert_eq!(expected_libraries.len(), 27);
    assert_eq!(libraries, expected_libraries);
    let mut expected_private: BTreeSet<_> = artifact
        .runtime_files
        .iter()
        .filter(|file| !core(&file.name))
        .map(|file| file.name.clone())
        .collect();
    expected_private.extend([artifact.dll_name.clone(), ".php_imagick.dll.menv".into()]);
    let actual: BTreeSet<_> = fs::read_dir(&private)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(actual, expected_private);
    assert_eq!(actual.len(), 144);
    assert_eq!(
        fs::read(private.join(".php_imagick.dll.menv")).unwrap(),
        artifact.artifact_id.as_bytes()
    );
    for file in &artifact.runtime_files {
        let path = if core(&file.name) {
            root.join(&file.name)
        } else {
            private.join(&file.name)
        };
        assert_eq!(fs::metadata(&path).unwrap().len(), file.size_bytes);
    }
}

fn assert_owned(service: &Service, id: &RuntimeId, artifact: &PhpExtensionArtifact) {
    let runtime = service.php_extension_runtime(id).unwrap().0;
    assert!(managed_extensions(&runtime).unwrap().contains(artifact));
    assert_layout(Path::new(&runtime.executable_path), artifact, true);
}

fn assert_loaded(executable: &Path, version: &str, enabled: bool) {
    let loaded = probe(executable, Some(&version_ini_path(executable).unwrap())).unwrap();
    assert_eq!(loaded.version, version);
    assert!(!loaded.had_startup_diagnostics);
    assert_eq!(
        loaded.modules.get("imagick").map(String::as_str),
        enabled.then_some("3.8.1")
    );
}

fn save_ini(
    service: &Service,
    ini: &WindowsPhpIniBackupStore,
    id: &RuntimeId,
    content: &str,
    external: bool,
) {
    let current = service.read_php_ini(id.as_str(), ini).unwrap();
    let path = current.path.as_ref().expect("installation php.ini");
    assert!(Path::new(path).is_absolute());
    let source = BackupSourceBinding {
        path: path.clone(),
        sha256: current.source_sha256.as_ref().unwrap().clone(),
    };
    let plan = service
        .plan_php_ini_save_with_options(
            request(ChangeAction::SaveIni, id, None),
            Some(source),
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
    assert_eq!(&saved.path, path);
    assert_eq!(
        fs::read(saved.backup_path.as_ref().unwrap()).unwrap(),
        current.content.as_bytes()
    );
    assert_eq!(fs::read(&saved.path).unwrap(), content.as_bytes());
    assert_eq!(
        service
            .apply_php_ini_save(&plan, Some(&token), content, ini)
            .unwrap(),
        saved
    );
}

fn apply_upgrade(service: &Service, files: &WindowsPhpUpgradeStore, plan: &ChangePlan) {
    service.validate_php_upgrade_approval(plan, files).unwrap();
    assert!(matches!(
        service.apply_php_upgrade(plan, None, files),
        Err(ApplicationError::ConfirmationRequired)
    ));
    let token = service.issue_confirmation_token(plan).unwrap();
    let receipt = service
        .apply_php_upgrade(plan, Some(&token), files)
        .unwrap();
    assert_eq!(receipt.status, OperationStatus::Succeeded);
    assert_eq!(
        service
            .apply_php_upgrade(plan, Some(&token), files)
            .unwrap(),
        receipt
    );
}

#[test]
#[ignore = "requires MENV_LIVE_EXTENSIONS=1 and isolated MENV_EXTENSION_ROOT with journaled PHP 8.5.11"]
fn live_imagick_lifecycle() {
    assert_eq!(std::env::var("MENV_LIVE_EXTENSIONS").as_deref(), Ok("1"));
    let root = isolated_root("MENV_EXTENSION_ROOT");
    let client = root.join("client");
    let data = root.join("data");
    let old_exe = client.join(r"env\php\8.5.11\php.exe");
    let next_exe = client.join(r"env\php\8.5.14\php.exe");
    let manual_dir = root.join(r"manual\imagick-8.5.11");
    let manual_exe = manual_dir.join("php.exe");
    let control = data.join("imagick-live");
    for path in [&client, &data] {
        ensure_no_reparse(path, false).unwrap();
        assert!(path.is_dir());
    }
    for path in [&next_exe, &manual_dir, &control] {
        ensure_no_reparse(path, true).unwrap();
    }
    assert!(
        !next_exe.parent().unwrap().exists()
            || (next_exe.is_file() && control.join("upgrade-started").is_file()),
        "PHP 8.5.14 must be created by this test's upgrade, or reused from its prior attempt"
    );
    let files = WindowsPhpExtensionStore {
        client_dir: client.clone(),
        data_root: data.clone(),
    };
    let upgrades = WindowsPhpUpgradeStore {
        client_dir: client,
        data_root: data.clone(),
    };
    let managed = |executable: &Path, version| {
        let mut runtime = verify(executable, version);
        runtime.ownership = Ownership::Managed;
        runtime.availability = Availability::Managed;
        runtime.activation = Activation::Disabled;
        assert!(PhpUpgradeStore::has_install_journal(&upgrades, &runtime).unwrap());
        runtime
    };
    let old = managed(&old_exe, "8.5.11");
    let old_id = old.id.clone();
    let artifacts = list_php_extensions().unwrap();
    let artifact = artifacts
        .iter()
        .find(|a| {
            a.name == "imagick" && a.version == "3.8.1" && a.matches("8.5.11", "nts", "x64", "vs17")
        })
        .unwrap();
    assert_eq!(artifact.runtime_files.len(), 169);
    assert_eq!(
        artifact
            .runtime_files
            .iter()
            .filter(|f| core(&f.name))
            .count(),
        27
    );
    fs::create_dir_all(&control).unwrap();
    keep(
        &control.join("scope"),
        format!("MEnv isolated Imagick live test\n{}\n", root.display()).as_bytes(),
    );
    let original_path = control.join("source-original.ini");
    if !original_path.exists() {
        assert_layout(&old_exe, artifact, false);
        assert_loaded(&old_exe, "8.5.11", false);
        keep(
            &original_path,
            &fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
        );
    }
    ensure_no_reparse(&original_path, false).unwrap();
    let original = fs::read_to_string(&original_path).unwrap();
    let enabled = format!(
        "{original}\r\n; isolated Imagick live test\r\nextension=\"{}\"\r\n",
        old_exe
            .with_file_name(r"ext\menv-imagick\php_imagick.dll")
            .display()
    );
    let current = fs::read_to_string(version_ini_path(&old_exe).unwrap()).unwrap();
    assert!(
        current == original || current == enabled,
        "source php.ini changed outside this test"
    );
    let reused = next_exe.is_file();
    let mut runtimes = vec![old];
    if reused {
        keep(&control.join("upgrade-started"), PHP_TARGET.as_bytes());
        runtimes.push(managed(&next_exe, "8.5.14"));
    }
    let run = control.join(format!("run-{}", Uuid::new_v4()));
    fs::create_dir(&run).unwrap();
    let db = SqliteEnvironmentStore::new(run.join("state.sqlite3"), None);
    db.save(&EnvironmentSnapshot {
        runtimes,
        ..Default::default()
    })
    .unwrap();
    // All runtimes stay disabled, so the fail-closed PATH port cannot touch user PATH.
    let service = Orchestrator::new(db.clone()).with_confirmation_store(db.clone());
    let ini = WindowsPhpIniBackupStore { data_root: data };
    println!(
        "Imagick milestone: isolated scope {} / evidence {} / target reused {reused}",
        root.display(),
        run.display()
    );

    if !manual_dir.exists() {
        assert!(!control.join("manual-complete").exists());
        fs::create_dir_all(manual_dir.parent().unwrap()).unwrap();
        copy_php_tree(old_exe.parent().unwrap(), &manual_dir);
    }
    let manual = verify(&manual_exe, "8.5.11");
    let manual_id = manual.id.clone();
    service.register_verified_runtime(manual).unwrap();
    let manual_ini = format!(
        "; isolated manual Imagick test\r\nextension_dir=\"{}\"\r\n",
        manual_dir.join("ext").display()
    );
    let manual_enabled = format!(
        "{manual_ini}extension=\"{}\"\r\n",
        manual_dir
            .join(r"ext\menv-imagick\php_imagick.dll")
            .display()
    );
    let outside = manual_dir.join("menv-imagick-external.txt");
    keep(&outside, EXTERNAL);
    if !control.join("manual-complete").exists() {
        assert!(matches!(
            service.plan_php_extension(
                request(ChangeAction::ManagePhpExtension, &manual_id, None),
                PhpExtensionAction::Install,
                &artifact.artifact_id,
                false,
                &files
            ),
            Err(ApplicationError::ConfirmationRequired)
        ));
        let current = service.read_php_ini(manual_id.as_str(), &ini).unwrap();
        assert!(
            current.content == original
                || current.content == manual_ini
                || current.content == manual_enabled
        );
        save_ini(&service, &ini, &manual_id, &manual_ini, true);
        let private = manual_dir.join(r"ext\menv-imagick");
        let unknown = private.join("menv-live-external.txt");
        if unknown.exists() {
            assert_eq!(fs::read(&unknown).unwrap(), EXTERNAL);
            fs::remove_file(&unknown).unwrap();
        }
        if !private.exists() {
            let library = artifact
                .runtime_files
                .iter()
                .find(|f| core(&f.name))
                .unwrap();
            let conflict = manual_dir.join(&library.name);
            keep(&conflict, EXTERNAL);
            let error = service
                .plan_php_extension(
                    request(ChangeAction::ManagePhpExtension, &manual_id, None),
                    PhpExtensionAction::Install,
                    &artifact.artifact_id,
                    true,
                    &files,
                )
                .unwrap_err();
            assert!(error.to_string().contains("ImageMagick"));
            assert_eq!(fs::read(&conflict).unwrap(), EXTERNAL);
            assert!(!private.exists());
            fs::remove_file(&conflict).unwrap();
            let plan = apply_extension(
                &service,
                &files,
                &manual_id,
                PhpExtensionAction::Install,
                &artifact.artifact_id,
                true,
            );
            assert!(plan.php_extension.as_ref().unwrap().manual);
        }
        assert_owned(&service, &manual_id, artifact);
        assert_loaded(&manual_exe, "8.5.11", false);
        save_ini(&service, &ini, &manual_id, &manual_enabled, true);
        assert_loaded(&manual_exe, "8.5.11", true);
        save_ini(&service, &ini, &manual_id, &manual_ini, true);
        keep(&unknown, EXTERNAL);
        assert!(service
            .plan_php_extension(
                request(ChangeAction::ManagePhpExtension, &manual_id, None),
                PhpExtensionAction::Uninstall,
                &artifact.artifact_id,
                true,
                &files
            )
            .is_err());
        assert_eq!(fs::read(&unknown).unwrap(), EXTERNAL);
        assert!(private.join("php_imagick.dll").is_file());
        fs::remove_file(&unknown).unwrap();
        apply_extension(
            &service,
            &files,
            &manual_id,
            PhpExtensionAction::Uninstall,
            &artifact.artifact_id,
            true,
        );
        assert_layout(&manual_exe, artifact, false);
        assert_loaded(&manual_exe, "8.5.11", false);
        assert_eq!(fs::read(&outside).unwrap(), EXTERNAL);
        assert_eq!(
            service
                .php_extension_runtime(&manual_id)
                .unwrap()
                .0
                .ownership,
            Ownership::Manual
        );
        keep(
            &control.join("manual-complete"),
            artifact.artifact_id.as_bytes(),
        );
    }
    println!("Imagick milestone: manual confirmation, root collision refusal, real load, unknown-file refusal and uninstall passed");

    if !control.join("complete").exists() {
        if !old_exe.with_file_name(r"ext\menv-imagick").exists() {
            let plan = apply_extension(
                &service,
                &files,
                &old_id,
                PhpExtensionAction::Install,
                &artifact.artifact_id,
                false,
            );
            let binding = plan.php_extension.as_ref().unwrap();
            assert_eq!(binding.runtime_file_count, Some(169));
            assert_eq!(binding.root_file_count, Some(27));
            assert_eq!(
                binding.bundle_sha256.as_deref(),
                Some(artifact.sha256.as_str())
            );
        }
        assert_owned(&service, &old_id, artifact);
        save_ini(&service, &ini, &old_id, &enabled, false);
        assert_loaded(&old_exe, "8.5.11", true);
        let error = service
            .plan_php_extension(
                request(ChangeAction::ManagePhpExtension, &old_id, None),
                PhpExtensionAction::Uninstall,
                &artifact.artifact_id,
                false,
                &files,
            )
            .unwrap_err();
        assert!(error.to_string().contains("停用 imagick"));
        assert_owned(&service, &old_id, artifact);
        assert_eq!(
            fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
            enabled.as_bytes()
        );
        println!("Imagick milestone: managed signed 170-file bundle, absolute ini save/backup, -c load and enabled uninstall refusal passed");

        let upgrade = service
            .plan_php_upgrade(
                request(ChangeAction::Upgrade, &old_id, None),
                Some(PHP_TARGET),
                Some("8.5.14"),
                &upgrades,
            )
            .unwrap();
        let binding = upgrade.php_upgrade.as_ref().unwrap();
        assert_eq!(binding.target_exists, reused);
        assert!(binding
            .extension_migrations
            .iter()
            .any(|m| m.dll_name == artifact.dll_name
                && m.artifact_id.as_deref() == Some(artifact.artifact_id.as_str())
                && m.enabled
                && m.action
                    == if reused {
                        PhpExtensionMigrationAction::ReuseTarget
                    } else {
                        PhpExtensionMigrationAction::Migrate
                    }));
        keep(&control.join("upgrade-started"), PHP_TARGET.as_bytes());
        if !reused {
            reserve_download(&root, PHP_TARGET);
        }
        apply_upgrade(&service, &upgrades, &upgrade);
        let next_id = RuntimeId::windows_php(next_exe.to_str().unwrap()).unwrap();
        assert_owned(&service, &next_id, artifact);
        assert_loaded(&next_exe, "8.5.14", true);
        assert_loaded(&old_exe, "8.5.11", true);
        let next_ini = fs::read(version_ini_path(&next_exe).unwrap()).unwrap();
        let migrated = String::from_utf8_lossy(&next_ini);
        assert!(!migrated.contains("8.5.11"));
        assert!(migrated.contains(
            &next_exe
                .with_file_name(r"ext\menv-imagick\php_imagick.dll")
                .display()
                .to_string()
        ));
        assert_eq!(
            fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
            enabled.as_bytes()
        );
        println!("Imagick milestone: real PHP 8.5.11 -> 8.5.14 upgrade and signed extension migration passed (target reused {reused})");

        let rollback = service
            .plan_php_upgrade(
                request(ChangeAction::Rollback, &next_id, Some(old_id.clone())),
                None,
                None,
                &upgrades,
            )
            .unwrap();
        assert!(rollback.php_upgrade.as_ref().unwrap().target_exists);
        apply_upgrade(&service, &upgrades, &rollback);
        assert_loaded(&old_exe, "8.5.11", true);
        assert_loaded(&next_exe, "8.5.14", true);
        assert_owned(&service, &old_id, artifact);
        assert_owned(&service, &next_id, artifact);
        assert_eq!(
            fs::read(version_ini_path(&next_exe).unwrap()).unwrap(),
            next_ini
        );
        println!(
            "Imagick milestone: rollback retained both PHP installations and their Imagick bundles"
        );

        save_ini(&service, &ini, &old_id, &original, false);
        assert_loaded(&old_exe, "8.5.11", false);
        apply_extension(
            &service,
            &files,
            &old_id,
            PhpExtensionAction::Uninstall,
            &artifact.artifact_id,
            false,
        );
        assert_layout(&old_exe, artifact, false);
        keep(&control.join("complete"), artifact.artifact_id.as_bytes());
    }
    keep(
        &control.join("manual-complete"),
        artifact.artifact_id.as_bytes(),
    );
    keep(&control.join("complete"), artifact.artifact_id.as_bytes());
    assert_layout(&old_exe, artifact, false);
    assert_layout(&manual_exe, artifact, false);
    assert_loaded(&old_exe, "8.5.11", false);
    assert_loaded(&manual_exe, "8.5.11", false);
    assert_eq!(
        fs::read(version_ini_path(&old_exe).unwrap()).unwrap(),
        original.as_bytes()
    );
    assert_eq!(fs::read(&outside).unwrap(), EXTERNAL);
    let next_id = RuntimeId::windows_php(next_exe.to_str().unwrap()).unwrap();
    assert_owned(&service, &next_id, artifact);
    assert_loaded(&next_exe, "8.5.14", true);
    let snapshot = db.load().unwrap();
    assert_eq!(snapshot.runtimes.len(), 3);
    assert!(snapshot
        .runtimes
        .iter()
        .all(|r| r.activation == Activation::Disabled));
    assert!(!snapshot.path_lease.enabled && snapshot.path_lease.entries.is_empty());
    assert!(snapshot.path_lease.php_commands.is_empty());
    println!("Imagick milestone: source restored, manual external files preserved, all 27 source root libraries and private files removed; PHP 8.5.14 + Imagick retained for image/site tests");
}
