use super::{is_same_local_path, target_record, ShimManager};
use crate::catalog::{create_client_php_install_spec, embedded_php_catalog};
use crate::install::install_php_artifact;
use crate::php_ini::{ensure_no_reparse, local_path, version_ini_path};
use cxszn_menv_ports::PortError;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use windows::Win32::System::Com::CoCreateGuid;

fn output_text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
#[ignore = "requires MENV_LIVE_COMPOSER=1, a fresh MENV_COMPOSER_TEST_ROOT and MENV_TEST_LAUNCHER"]
fn live_composer() {
    assert_eq!(std::env::var("MENV_LIVE_COMPOSER").as_deref(), Ok("1"));
    let root = PathBuf::from(
        std::env::var_os("MENV_COMPOSER_TEST_ROOT").expect("MENV_COMPOSER_TEST_ROOT"),
    );
    let root = PathBuf::from(local_path(&root).unwrap());
    ensure_no_reparse(&root, true).unwrap();
    if !root.exists() {
        fs::create_dir(&root).unwrap();
    }
    let marker = root.join(".menv-composer-live");
    ensure_no_reparse(&marker, true).unwrap();
    if !marker.is_file() {
        assert!(
            fs::read_dir(&root).unwrap().next().is_none(),
            "use a fresh isolated test root"
        );
        fs::File::create_new(&marker).unwrap();
    }

    let source = PathBuf::from(std::env::var_os("MENV_TEST_LAUNCHER").expect("MENV_TEST_LAUNCHER"));
    let source = PathBuf::from(local_path(&source).unwrap());
    assert!(source.ends_with("cxszn-menv.exe") && source.is_file());
    let source_phar = source.with_file_name("composer.phar");
    for file in [&source, &source_phar] {
        ensure_no_reparse(file, false).unwrap();
        assert!(file.is_file());
    }

    let run = root.join(format!("run-{:?}", unsafe { CoCreateGuid() }.unwrap()));
    let bin = run.join("data/bin");
    let host = run.join("host");
    let project = run.join("中文 项目");
    let profile = run.join("profile");
    let app_data = profile.join("AppData/Roaming");
    let local_data = profile.join("AppData/Local");
    let composer_home = run.join("composer-home");
    let composer_cache = run.join("composer-cache");
    let temp = run.join("temp");
    fs::create_dir(&run).unwrap();
    for dir in [
        &bin,
        &host,
        &project,
        &app_data,
        &local_data,
        &composer_home,
        &composer_cache,
        &temp,
    ] {
        fs::create_dir_all(dir).unwrap();
    }
    let launcher = host.join("cxszn-menv.exe");
    let phar = host.join("composer.phar");
    fs::copy(source, &launcher).unwrap();
    fs::copy(source_phar, &phar).unwrap();

    let windows = PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot"));
    let system = windows.join("System32");
    let path = std::env::join_paths([&bin, &system]).unwrap();
    let command = |executable: &Path| {
        let mut command = Command::new(executable);
        command
            .current_dir(&project)
            .env_clear()
            .env("SystemRoot", &windows)
            .env("WINDIR", &windows)
            .env("ComSpec", system.join("cmd.exe"))
            .env("PATH", &path)
            .env("PATHEXT", ".COM;.EXE;.BAT;.CMD")
            .env("HOME", &profile)
            .env("USERPROFILE", &profile)
            .env("APPDATA", &app_data)
            .env("LOCALAPPDATA", &local_data)
            .env("COMPOSER_HOME", &composer_home)
            .env("COMPOSER_CACHE_DIR", &composer_cache)
            .env("COMPOSER_DISABLE_NETWORK", "1")
            .env("PHP_INI_SCAN_DIR", "")
            .env("TEMP", &temp)
            .env("TMP", &temp);
        command
    };
    let run_shim = |name: &str, args: &[&str]| {
        command(&bin.join(format!("{name}.exe")))
            .args(args)
            .output()
            .unwrap_or_else(|error| panic!("start {name}: {error}"))
    };

    let catalog = embedded_php_catalog().unwrap();
    let php = |artifact: &str, version: &str| {
        let spec = create_client_php_install_spec(
            &catalog,
            artifact,
            &root.join("data"),
            &root.join("client"),
        )
        .unwrap();
        let executable = spec.managed_directory.join("php.exe");
        let attempt = root.join(format!("{artifact}.attempted"));
        ensure_no_reparse(&executable, true).unwrap();
        ensure_no_reparse(&attempt, true).unwrap();
        if !executable.is_file() {
            fs::File::create_new(&attempt)
                .unwrap_or_else(|error| panic!("reserve a single download of {artifact}: {error}"));
            install_php_artifact(&spec)
                .unwrap_or_else(|error| panic!("install {artifact}: {error}"));
        }
        assert!(
            attempt.is_file(),
            "use only this suite's installed PHP seeds"
        );
        assert!(version_ini_path(&executable).unwrap().is_file());
        let output = command(&executable).args(["-n", "-v"]).output().unwrap();
        assert!(
            output.status.success()
                && output
                    .stdout
                    .starts_with(format!("PHP {version} ").as_bytes()),
            "{}",
            output_text(&output)
        );
        executable
    };
    let php83 = php("php-8.3.38-nts-x64", "8.3.38");
    let php85 = php("php-8.5.11-nts-x64", "8.5.11");

    let manager = ShimManager::new(&bin).unwrap();
    let legacy = BTreeMap::from([("php".into(), php83.clone())]);
    fs::hard_link(&php83, bin.join("php.exe")).unwrap();
    fs::write(
        bin.join("php.target"),
        target_record(php83.to_str().unwrap(), None),
    )
    .unwrap();
    let enabled = BTreeMap::from([
        ("php".into(), php83.clone()),
        ("composer".into(), php83.clone()),
        ("php83".into(), php83.clone()),
        ("composer83".into(), php83.clone()),
        ("php85".into(), php85.clone()),
        ("composer85".into(), php85.clone()),
    ]);
    let sync = |before: &BTreeMap<_, _>, after: &BTreeMap<_, _>| {
        manager
            .sync_commands(before, after, Some(&launcher), None, || Ok(()))
            .unwrap();
    };
    let active_phar = bin.join("composer.phar");
    fs::write(&active_phar, b"foreign").unwrap();
    assert!(manager
        .sync_commands(&legacy, &enabled, Some(&launcher), None, || Ok(()))
        .is_err());
    assert_eq!(fs::read(&active_phar).unwrap(), b"foreign");
    fs::remove_file(&active_phar).unwrap();
    assert!(manager
        .sync_commands(&legacy, &enabled, Some(&launcher), None, || {
            assert!(active_phar.is_file());
            Err(PortError::Platform("first publish rollback".into()))
        })
        .is_err());
    assert!(!active_phar.exists());
    sync(&legacy, &enabled);
    assert_eq!(fs::read(&active_phar).unwrap(), fs::read(&phar).unwrap());
    fs::write(
        project.join("composer.phar"),
        b"do not run this project-local file",
    )
    .unwrap();

    let composer_version = |name: &str, version: &str| {
        let output = run_shim(name, &["-V"]);
        let text = output_text(&output);
        assert!(
            output.status.success()
                && text.contains("Composer version 2.11.4")
                && text.contains(version),
            "{name} -V: {text}"
        );
    };
    for (name, version) in [("php", "8.3.38"), ("php83", "8.3.38"), ("php85", "8.5.11")] {
        let output = run_shim(name, &["-v"]);
        assert!(
            output.status.success()
                && output
                    .stdout
                    .starts_with(format!("PHP {version} ").as_bytes()),
            "{name}: {}",
            output_text(&output)
        );
    }
    composer_version("composer", "8.3.38");
    composer_version("composer83", "8.3.38");
    composer_version("composer85", "8.5.11");
    for (alias, version) in [
        ("composer", "8.3.38"),
        ("composer83", "8.3.38"),
        ("composer85", "8.5.11"),
    ] {
        let located = command(&system.join("where.exe"))
            .arg(alias)
            .output()
            .unwrap();
        assert!(located.status.success());
        let first = String::from_utf8_lossy(&located.stdout);
        assert!(is_same_local_path(
            Path::new(first.lines().next().unwrap()),
            &bin.join(format!("{alias}.exe"))
        ));
        println!("{alias} -V -> Composer 2.11.4, PHP {version}");
    }
    let scan_dir = run.join("extra-ini");
    fs::create_dir(&scan_dir).unwrap();
    fs::write(scan_dir.join("enable.ini"), "extension=openssl\n").unwrap();
    let enabled_ssl = command(&bin.join("composer85.exe"))
        .env("PHP_INI_SCAN_DIR", scan_dir)
        .arg("-V")
        .output()
        .unwrap();
    let text = output_text(&enabled_ssl);
    assert!(
        enabled_ssl.status.success() && !text.contains("already loaded") && text.contains("2.11.4"),
        "{text}"
    );
    let original_ini = fs::read(version_ini_path(&php83).unwrap()).unwrap();
    let openssl = || run_shim("php83", &["-r", "echo (int)extension_loaded('openssl');"]);
    assert_eq!(openssl().stdout, b"0");

    fs::write(
        project.join("composer.json"),
        serde_json::to_vec(&json!({
            "name": "menv/acceptance",
            "version": "1.0.0",
            "repositories": [{"packagist.org": false}],
            "scripts": {"probe": "@php probe.php", "fail": "@php fail.php"}
        }))
        .unwrap(),
    )
    .unwrap();
    fs::write(project.join("probe.php"), "<?php echo json_encode([PHP_VERSION, PHP_BINARY, php_ini_loaded_file(), getcwd(), array_slice($argv, 1)]), PHP_EOL;").unwrap();
    fs::write(project.join("fail.php"), "<?php exit(23);").unwrap();
    let output = run_shim(
        "composer83",
        &["--no-plugins", "--no-scripts", "dump-autoload"],
    );
    assert!(output.status.success(), "{}", output_text(&output));
    assert!(project.join("vendor/autoload.php").is_file());
    let install = run_shim(
        "composer85",
        &[
            "--no-plugins",
            "--no-scripts",
            "install",
            "--no-interaction",
        ],
    );
    assert!(install.status.success(), "{}", output_text(&install));
    assert!(project.join("composer.lock").is_file());
    assert_eq!(openssl().stdout, b"0");
    assert_eq!(
        fs::read(version_ini_path(&php83).unwrap()).unwrap(),
        original_ini
    );
    println!("Composer-only OpenSSL, existing OpenSSL, offline dump-autoload and install OK");
    for (name, version, executable) in [
        ("composer83", "8.3.38", &php83),
        ("composer85", "8.5.11", &php85),
    ] {
        let output = run_shim(
            name,
            &[
                "--no-plugins",
                "run-script",
                "probe",
                "--",
                "中文 参数",
                "two words",
            ],
        );
        assert!(output.status.success(), "{name}: {}", output_text(&output));
        let values: Value = serde_json::from_slice(&output.stdout)
            .unwrap_or_else(|error| panic!("{name} probe: {error}: {}", output_text(&output)));
        assert_eq!(values[0], version);
        let ini = version_ini_path(executable).unwrap();
        for (index, expected) in [
            (1, executable.as_path()),
            (2, ini.as_path()),
            (3, project.as_path()),
        ] {
            assert!(
                is_same_local_path(Path::new(values[index].as_str().unwrap()), expected),
                "{name} probe: {values}"
            );
        }
        assert_eq!(values[4], json!(["中文 参数", "two words"]));
    }
    let output = run_shim("composer85", &["--no-plugins", "run-script", "fail"]);
    assert_eq!(output.status.code(), Some(23), "{}", output_text(&output));

    let mut switched = enabled.clone();
    switched.insert("php".into(), php85.clone());
    switched.insert("composer".into(), php85.clone());
    sync(&enabled, &switched);
    composer_version("composer", "8.5.11");
    composer_version("composer83", "8.3.38");
    println!("Default switched to PHP 8.5.11; composer83 still uses 8.3.38. PHP_BINARY, ini, cwd, arguments and exit code verified.");
    let only83 = BTreeMap::from([
        ("php83".into(), php83.clone()),
        ("composer83".into(), php83),
    ]);
    let removed = ["php", "composer", "php85", "composer85"];
    let check_removed = || {
        for name in removed {
            let exe = bin.join(format!("{name}.exe"));
            assert!(!exe.with_extension("target").exists());
            assert_eq!(
                command(&exe).output().unwrap_err().kind(),
                ErrorKind::NotFound
            );
        }
    };
    let failure = manager.sync_commands(&switched, &only83, Some(&launcher), None, || {
        check_removed();
        Err(PortError::Platform("simulated commit failure".into()))
    });
    assert!(
        matches!(failure, Err(PortError::Platform(message)) if message == "simulated commit failure")
    );
    composer_version("composer", "8.5.11");
    composer_version("composer85", "8.5.11");
    sync(&switched, &only83);
    check_removed();
    composer_version("composer83", "8.3.38");
    sync(&only83, &enabled);
    composer_version("composer", "8.3.38");
    composer_version("composer85", "8.5.11");

    fs::remove_file(&phar).unwrap();
    composer_version("composer", "8.3.38");
    let approved = fs::read(&active_phar).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(&active_phar)
        .unwrap()
        .write_all(b"changed fixture")
        .unwrap();
    let output = run_shim("composer85", &["-V"]);
    assert!(
        !output.status.success() && !output_text(&output).contains("Composer version "),
        "{}",
        output_text(&output)
    );
    let output = run_shim("php85", &["-n", "-v"]);
    assert!(output.status.success(), "{}", output_text(&output));
    fs::write(&active_phar, approved).unwrap();
    assert!(manager
        .sync_commands(&enabled, &BTreeMap::new(), None, None, || {
            assert!(!active_phar.exists());
            Err(PortError::Platform("final removal rollback".into()))
        })
        .is_err());
    composer_version("composer85", "8.5.11");
    manager
        .sync_commands(&enabled, &BTreeMap::new(), None, None, || Ok(()))
        .unwrap();
    check_removed();
    assert_eq!(fs::read_dir(&bin).unwrap().count(), 0);
    println!(
        "Composer Windows acceptance passed. Fixture retained at {}",
        run.display()
    );
}
