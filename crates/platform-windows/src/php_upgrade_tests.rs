use super::*;
use std::fs;

const ARTIFACT: &str = "php-8.3.38-nts-x64";
const PLAN: &str = "dea570f3-b5e3-4a68-abc2-04574906d33c";

struct Fixture {
    root: PathBuf,
    store: WindowsPhpUpgradeStore,
    source: RuntimeRecord,
    dest: PathBuf,
    ini: PathBuf,
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn installed(path: &Path, version: &str) -> RuntimeRecord {
    let executable = path.join("php.exe");
    write(&executable, b"not a PHP executable");
    let name = local_path(&executable).unwrap();
    let mut record = RuntimeRecord::discovered(
        RuntimeId::windows_php(&name).unwrap(),
        RuntimeFamily::Php,
        version,
        Architecture::X64,
        name,
        RuntimeSource::ManagedCatalog,
    );
    record.thread_safety = PhpThreadSafety::Nts;
    record.root_path = local_path(path).unwrap();
    record
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv-up-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let store = WindowsPhpUpgradeStore {
            client_dir: root.join("MEnv Client"),
            data_root: root.join("data"),
        };
        let source = installed(
            &store.data_root.join(r"versions\php\8.3.35\x86_64"),
            "8.3.35",
        );
        let dest = store.client_dir.join(r"env\php\8.3.38");
        let ini = php_ini_path(&store.data_root, Path::new(&source.executable_path)).unwrap();
        Self {
            root,
            store,
            source,
            dest,
            ini,
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn preview_checks_signed_patch_build_and_fixed_layout_without_writes() {
    let f = Fixture::new();
    let preview = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    assert_eq!(
        preview.target_executable,
        local_path(&f.dest.join("php.exe")).unwrap()
    );
    assert!(!preview.target_exists && preview.config_source.is_none() && !f.dest.exists());
    for other in ["php-8.4.29-nts-x64", "php-8.3.35-nts-x64", "unknown"] {
        assert!(f.store.inspect(&f.source, Some(other), None).is_err());
    }
    let mut wrong = f.source.clone();
    wrong.thread_safety = PhpThreadSafety::Ts;
    assert!(f.store.inspect(&wrong, Some(ARTIFACT), None).is_err());
    let external = installed(&f.root.join("outside"), "8.3.35");
    assert!(f.store.inspect(&external, Some(ARTIFACT), None).is_err());
    write(&f.dest.join("keep"), b"other");
    assert!(f.store.inspect(&f.source, Some(ARTIFACT), None).is_err());
    assert_eq!(fs::read(f.dest.join("keep")).unwrap(), b"other");
}

#[test]
fn legacy_ini_is_supported_and_changed_contents_invalidate_approval() {
    let f = Fixture::new();
    write(&f.ini, ";extension=ignored\r\nextension = php_curl.dll ; keep\r\nzend_extension=xdebug\nextension=redis\n");
    let preview = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    assert_eq!(preview.config_source.as_deref(), f.ini.to_str());
    assert_eq!(preview.extensions, ["curl", "redis", "xdebug"]);
    assert_eq!(preview.external_extensions, ["redis", "xdebug"]);
    write(&f.ini, "extension = pdo_mysql\n");
    assert!(f
        .store
        .apply(&f.source, None, &preview, PLAN, &mut |_| panic!("stale"))
        .is_err());
    assert!(!f.dest.exists());
}

#[test]
fn upgrade_uses_local_ini_when_the_legacy_mirror_agrees_and_rejects_conflicts() {
    let f = Fixture::new();
    let ini = Path::new(&f.source.root_path).join("php.ini");
    write(&f.ini, "extension=curl");
    write(&ini, "extension=curl");
    let preview = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    assert_eq!(preview.config_source.as_deref(), ini.to_str());
    assert_eq!(preview.extensions, ["curl"]);
    write(&f.ini, "extension=mbstring");
    assert!(f.store.inspect(&f.source, Some(ARTIFACT), None).is_err());
    assert_eq!(fs::read(&f.ini).unwrap(), b"extension=mbstring");
    assert_eq!(fs::read(&ini).unwrap(), b"extension=curl");
}

#[test]
fn upgrade_reuses_installed_config_and_rollback_keeps_previous_config_even_on_probe_failure() {
    let f = Fixture::new();
    let target = installed(&f.dest, "8.3.38");
    let local = f.dest.join("php.ini");
    write(&local, "extension=curl");
    write(&f.ini, "extension=mbstring");
    let change = f
        .store
        .inspect(&f.source, Some(ARTIFACT), Some(&target))
        .unwrap();
    assert!(change.target_exists);
    assert_eq!(change.config_source.as_deref(), local.to_str());
    assert_eq!(change.extensions, ["curl"]);
    let rollback = f.store.inspect(&target, None, Some(&f.source)).unwrap();
    assert_eq!(rollback.config_source.as_deref(), f.ini.to_str());
    assert_eq!(rollback.extensions, ["mbstring"]);
    assert!(f
        .store
        .apply(&target, Some(&f.source), &rollback, PLAN, &mut |_| panic!(
            "unverified"
        ))
        .is_err());
    assert_eq!(fs::read(&local).unwrap(), b"extension=curl");
    assert_eq!(fs::read(&f.ini).unwrap(), b"extension=mbstring");
}

#[test]
fn inherited_ini_moves_internal_paths_preserves_comments_and_blocks_external_dll() {
    let ini = "; note\r\nextension_dir = \"ext\" ; keep\r\nmemory_limit=384M\r\nzend_extension='C:\\old\\ext\\php_opcache.dll'\r\nextension=C:\\external\\php_redis.dll\r\n";
    let config = prepare_ini(ini, r"C:\old", r"C:\new server", true).unwrap();
    assert_eq!(config.text, "; note\r\nextension_dir = \"C:\\new server\\ext\" ; keep\r\nmemory_limit=384M\r\nzend_extension='C:\\new server\\ext\\php_opcache.dll'\r\nextension=C:\\external\\php_redis.dll\r\n");
    assert_eq!(config.external, ["redis"]);
    assert!(config.blocked.contains(&"redis".to_string()));
}

#[test]
fn failed_fresh_upgrade_reverts_only_its_own_new_files_and_can_retry() {
    let f = Fixture::new();
    let ini = f.dest.join("php.ini");
    write(&f.ini, "memory_limit=128M");
    for _ in 0..2 {
        let preview = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
        let target = installed(&f.dest, "8.3.38");
        write(&ini, "memory_limit=128M");
        let identity = entry_identity(&f.dest, Access::Inspect).unwrap();
        let failure = f.store.finish_new(
            &f.source,
            &preview,
            &identity,
            b"memory_limit=128M",
            |_, _| Ok(target),
            &mut |_| {
                assert_eq!(fs::read(&ini).unwrap(), b"memory_limit=128M");
                Err(PortError::Platform("commit failed".into()))
            },
        );
        assert!(matches!(failure, Err(PortError::Platform(ref msg)) if msg == "commit failed"));
        assert!(!f.dest.exists() && !ini.exists());
        assert_eq!(fs::read(&f.ini).unwrap(), b"memory_limit=128M");
    }
}

#[test]
fn changing_the_source_during_download_blocks_the_switch_and_keeps_the_edit() {
    let f = Fixture::new();
    write(&f.ini, "memory_limit=128M");
    let preview = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    let target = installed(&f.dest, "8.3.38");
    write(&f.dest.join("php.ini"), "memory_limit=128M");
    let identity = entry_identity(&f.dest, Access::Inspect).unwrap();
    write(&f.ini, "memory_limit=512M");
    let result = f.store.finish_new(
        &f.source,
        &preview,
        &identity,
        b"memory_limit=128M",
        |_, _| Ok(target),
        &mut |_| panic!("stale source was committed"),
    );
    assert!(result.is_err());
    assert!(!f.dest.exists());
    assert_eq!(fs::read(&f.ini).unwrap(), b"memory_limit=512M");
}

#[test]
fn changing_new_ini_during_a_probe_does_not_commit_or_remove_the_replacement() {
    let f = Fixture::new();
    write(&f.ini, "memory_limit=128M");
    let preview = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    let target = installed(&f.dest, "8.3.38");
    write(&f.dest.join("php.ini"), "memory_limit=128M");
    let identity = entry_identity(&f.dest, Access::Inspect).unwrap();
    let result = f.store.finish_new(
        &f.source,
        &preview,
        &identity,
        b"memory_limit=128M",
        |ini, _| {
            fs::rename(ini, ini.with_extension("saved")).unwrap();
            write(ini, "external edit");
            Ok(target)
        },
        &mut |_| panic!("changed destination was committed"),
    );
    assert!(result.is_err());
    let ini = f.dest.join("php.ini");
    assert_eq!(fs::read(ini).unwrap(), b"external edit");
}

#[test]
fn rejects_unconfirmed_external_ini_and_malformed_extension_values() {
    let mut f = Fixture::new();
    f.source.ini.path = Some(r"C:\project\php.ini".into());
    assert!(f.store.inspect(&f.source, Some(ARTIFACT), None).is_err());
    for ini in [
        "extension = \"php_\nredis.dll\"",
        "extension = ${UNKNOWN}",
        "extension = \"no end",
    ] {
        assert!(
            prepare_ini(ini, r"C:\old", r"C:\new", true).is_err(),
            "{ini:?}"
        );
    }
}

#[test]
fn module_validation_needs_complete_output_no_startup_warnings_and_every_enabled_extension() {
    let output = "[PHP Modules]\r\ncurl\r\nZend OPcache\r\n\r\n[Zend Modules]\r\nZend OPcache\r\n";
    let modules = ["curl".into(), "opcache".into()];
    assert!(modules_loaded(output, &modules));
    assert!(!modules_loaded(output, &["redis".into()]));
    assert!(!modules_loaded(
        &format!("Warning: startup failed\n{output}"),
        &modules
    ));
    assert!(!modules_loaded("[PHP Modules]\ncurl\n", &["curl".into()]));
}

#[test]
fn published_install_proves_ownership_but_failed_upgrade_does_not() {
    let f = Fixture::new();
    let target = installed(&f.dest, "8.3.38");
    let (_, spec) = f.store.latest(&f.source, "8.3.35", ARTIFACT).unwrap();
    assert!(!f.store.has_install_journal(&target).unwrap());
    append_install_journal_for_plan(&spec, "published", None, Some(PLAN)).unwrap();
    assert!(f.store.has_install_journal(&target).unwrap());
    append_install_journal_for_plan(&spec, "failed", Some("PHP_UPGRADE_FAILED"), Some(PLAN))
        .unwrap();
    assert!(!f.store.has_install_journal(&target).unwrap());
}

#[test]
fn never_probe_a_different_dll_than_the_configured_file() {
    for ini in [
        r"extension = curl.dll",
        r"extension = C:\new\ext\curl",
        r"extension = C:\other\ext\php_curl.dll",
    ] {
        let config = prepare_ini(ini, r"C:\old", r"C:\new", true).unwrap();
        assert_eq!(config.blocked, ["curl"], "{ini:?}");
    }
}

#[test]
fn an_explicit_unverified_module_is_reported_without_starting_php() {
    let f = Fixture::new();
    let target = installed(&f.dest, "8.3.38");
    write(&f.dest.join("php.ini"), "extension=redis");
    let plan = f
        .store
        .inspect(&f.source, Some(ARTIFACT), Some(&target))
        .unwrap();
    let error = f
        .store
        .apply(&f.source, Some(&target), &plan, PLAN, &mut |_| {
            panic!("missing DLL was committed")
        })
        .unwrap_err();
    assert!(error.to_string().contains("redis"));
    assert!(f.dest.join("php.exe").is_file());
}

#[test]
fn blocks_missing_local_ca_preload_and_path_list_dependencies_before_download() {
    let f = Fixture::new();
    let old = &f.source.root_path;
    write(&Path::new(old).join("bootstrap.php"), b"not executed");
    write(&Path::new(old).join(r"ext\custom.php"), b"not executed");
    write(&Path::new(old).join(r"custom\ca.pem"), b"ca");
    write(
        &Path::new(old).join(r"custom\bootstrap.php"),
        b"not executed",
    );
    for (key, value) in [
        ("curl.cainfo", format!(r"{old}\custom\ca.pem")),
        ("openssl.cafile", format!(r"{old}\custom\ca.pem")),
        ("opcache.preload", format!(r"{old}\custom\bootstrap.php")),
        ("auto_prepend_file", format!(r"{old}\custom\bootstrap.php")),
        ("include_path", format!(r".;{old};C:\shared")),
        ("include_path", format!(r".;{old}\ext;C:\shared")),
        ("include_path", format!(r".;{old}\custom;C:\shared")),
        ("include_path", format!(r".;{old}\custom\;C:\shared")),
        ("session.save_path", format!(r"2;0600;{old}\custom")),
    ] {
        write(&f.ini, format!(r#"{key} = "{value}" ; preserve"#));
        let error = f
            .store
            .inspect(&f.source, Some(ARTIFACT), None)
            .unwrap_err();
        assert!(error.to_string().contains(key) && error.to_string().contains("共享目录"));
        assert!(!f.dest.exists());
    }
    write(&f.ini, format!(";curl.cainfo=\"{old}\\custom\\ca.pem\"\ninclude_path=\".;{old}-other\\custom;C:\\shared\""));
    assert!(f.store.inspect(&f.source, Some(ARTIFACT), None).is_ok());
}

#[test]
fn recognizes_versioned_xdebug_dll_and_specific_php_module_display_names() {
    let ini =
        "zend_extension=php_xdebug-3.4.0-8.3-vs16-nts-x86_64.dll\nextension=php_com_dotnet.dll";
    let config = prepare_ini(ini, r"C:\old", r"C:\new", true).unwrap();
    assert_eq!(config.external, ["xdebug-3.4.0-8.3-vs16-nts-x86_64"]);
    let output = "[PHP Modules]\ncom_dotnet\nxdebug\n\n[Zend Modules]\nXdebug\n";
    assert!(modules_loaded(output, &config.names()));
    assert!(!modules_loaded(output, &["xdebugger".into()]));
}
