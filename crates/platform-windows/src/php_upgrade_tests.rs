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
fn preview_classifies_unmanaged_dlls_and_blocks_an_enabled_one_before_download() {
    let f = Fixture::new();
    let ext = Path::new(&f.source.root_path).join("ext");
    write(&ext.join("php_CURL.dll"), b"bundled");
    write(&ext.join("php_dl_test.dll"), b"bundled");
    write(&ext.join("php_zend_test.dll"), b"bundled");
    write(&ext.join("php_redis.dll"), b"unmanaged");
    write(&ext.join("php_xdebug.dll"), b"unmanaged");
    write(&f.ini, ";extension=redis\nzend_extension=xdebug");
    let plan = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    let items = &plan.extension_migrations;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].dll_name, "php_redis.dll");
    assert_eq!(items[0].action, PhpExtensionMigrationAction::KeepSource);
    assert!(!items[0].enabled);
    assert_eq!(items[1].dll_name, "php_xdebug.dll");
    assert_eq!(items[1].action, PhpExtensionMigrationAction::Block);
    assert!(items[1].enabled && items[1].reason.contains("停用"));
    let error = f
        .store
        .apply(&f.source, None, &plan, PLAN, &mut |_| panic!("blocked"))
        .unwrap_err();
    assert!(error.to_string().contains("xdebug"));
    assert!(!f.dest.exists());
    assert_eq!(fs::read(ext.join("php_redis.dll")).unwrap(), b"unmanaged");
}

#[test]
fn existing_targets_plan_their_own_dlls_without_copying_either_direction() {
    let f = Fixture::new();
    let target = installed(&f.dest, "8.3.38");
    let source_dll = Path::new(&f.source.root_path).join(r"ext\php_redis.dll");
    let target_dll = f.dest.join(r"ext\php_xdebug.dll");
    write(&source_dll, b"original redis");
    write(&target_dll, b"original xdebug");
    for (source, previous, artifact, dll) in [
        (&f.source, &target, Some(ARTIFACT), "php_xdebug.dll"),
        (&target, &f.source, None, "php_redis.dll"),
    ] {
        let plan = f.store.inspect(source, artifact, Some(previous)).unwrap();
        let items = &plan.extension_migrations;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].dll_name, dll);
        assert_eq!(items[0].action, PhpExtensionMigrationAction::ReuseTarget);
        assert!(f
            .store
            .apply(source, Some(previous), &plan, PLAN, &mut |_| panic!(
                "invalid exe"
            ))
            .is_err());
    }
    assert_eq!(fs::read(source_dll).unwrap(), b"original redis");
    assert_eq!(fs::read(target_dll).unwrap(), b"original xdebug");
}

#[test]
fn signed_build_migration_preserves_disabled_modules_and_rejects_incompatible_enabled_ones() {
    use crate::php_extension_catalog::list_php_extensions;
    use PhpExtensionMigrationAction::*;
    let f = Fixture::new();
    let (_, mut spec) = f.store.latest(&f.source, "8.3.35", ARTIFACT).unwrap();
    let catalog = list_php_extensions().unwrap();
    let redis = catalog
        .iter()
        .find(|a| a.name == "redis" && a.matches("8.3", "nts", "x64", "vs16"))
        .unwrap();
    let disabled = Config::default();
    let enabled = prepare_ini("extension=redis", r"C:\old", r"C:\new", true).unwrap();
    let wrong = prepare_ini("zend_extension=redis", r"C:\old", r"C:\new", true).unwrap();
    let plan = |config: &Config, fresh: Option<(&str, &PhpArtifactInstallSpec)>| {
        extensions::classify("redis", config, Some(redis), fresh)
    };
    let item = plan(&disabled, Some(("8.3.38", &spec)));
    assert_eq!(item.action, Migrate);
    assert!(!item.enabled);
    assert_eq!(item.artifact_id.as_ref(), Some(&redis.artifact_id));
    assert_eq!(plan(&enabled, Some(("8.3.38", &spec))).action, Migrate);
    assert_eq!(plan(&enabled, None).action, ReuseTarget);
    assert_eq!(plan(&wrong, Some(("8.3.38", &spec))).action, Block);
    assert_eq!(plan(&enabled, Some(("8.4.29", &spec))).action, Block);
    spec.file_name = spec.file_name.replace("vs16", "vs17");
    assert_eq!(plan(&disabled, Some(("8.3.38", &spec))).action, KeepSource);
    assert_eq!(plan(&enabled, Some(("8.3.38", &spec))).action, Block);
    spec.file_name = "php-8.3.38-Win32-vs16-x64.zip".into();
    assert_eq!(plan(&enabled, Some(("8.3.38", &spec))).action, Block);
    spec.file_name = "php-8.3.38-nts-Win32-vs16-x86.zip".into();
    assert_eq!(plan(&enabled, Some(("8.3.38", &spec))).action, Block);
}

#[test]
fn a_bundled_name_never_allows_an_external_dll_or_collapses_a_second_prefix() {
    let f = Fixture::new();
    let ext = Path::new(&f.source.root_path).join("ext");
    write(&ext.join("php_php_curl.dll"), b"unmanaged");
    write(&f.ini, r"extension=C:\external\php_curl.dll");
    let preview = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    let items = &preview.extension_migrations;
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].action, PhpExtensionMigrationAction::Block);
    assert_eq!(items[1].dll_name, "php_php_curl.dll");
    assert_eq!(items[1].action, PhpExtensionMigrationAction::KeepSource);
}

#[test]
fn published_dll_must_still_match_its_receipt_before_the_final_probe() {
    let f = Fixture::new();
    let mut binding = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    binding
        .extension_migrations
        .push(cxszn_menv_domain::PhpExtensionMigration {
            dll_name: "php_redis.dll".into(),
            artifact_id: Some("php_redis-6.3.0-8.3-nts-vs16-x64".into()),
            enabled: false,
            action: PhpExtensionMigrationAction::Migrate,
            reason: "测试".into(),
        });
    installed(&f.dest, "8.3.38");
    write(
        &f.dest.join(r"ext\php_redis.dll"),
        b"changed after first verification",
    );
    let error = verify(&binding, &f.source.thread_safety, None, &Config::default()).unwrap_err();
    assert!(error.to_string().contains("php_redis.dll"), "{error}");
}

#[test]
fn change_to_source_dll_during_a_new_install_rolls_back_only_the_new_target() {
    let f = Fixture::new();
    let dll = Path::new(&f.source.root_path).join(r"ext\php_custom.dll");
    write(&dll, b"original");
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
        |_, _| {
            write(&dll, b"edited while staging");
            Ok(target)
        },
        &mut |_| panic!("stale DLL inventory was committed"),
    );
    assert!(result.is_err());
    assert!(!f.dest.exists());
    assert_eq!(fs::read(dll).unwrap(), b"edited while staging");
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
fn inherited_ini_moves_only_the_private_imagick_dll_and_keeps_the_extension_root() {
    for value in [
        r"'C:\old\ext\menv-imagick\php_imagick.dll'",
        r"ext/menv-imagick/php_imagick.dll",
        r".\ext\menv-imagick\php_imagick.dll",
    ] {
        let config = prepare_ini(
            &format!(
                "extension_dir=ext ; bundled\r\nextension={value} ; signed\r\nextension=curl\r\n"
            ),
            r"C:\old",
            r"C:\new server",
            true,
        )
        .unwrap();
        assert_eq!(config.names(), ["curl", "imagick"]);
        assert_eq!(config.external, ["imagick"]);
        assert!(config.blocked.is_empty(), "{value}: {:?}", config.blocked);
        assert_eq!(
            config.text,
            "extension_dir=\"C:\\new server\\ext\" ; bundled\r\nextension=\"C:\\new server\\ext\\menv-imagick\\php_imagick.dll\" ; signed\r\nextension=curl\r\n"
        );
    }
    for value in [
        r"imagick",
        r"C:\old\ext\php_imagick.dll",
        r"C:\other\ext\menv-imagick\php_imagick.dll",
        r"C:\new\ext\menv-imagick\php_imagick.dll",
        r"ext\extra\..\menv-imagick\php_imagick.dll",
    ] {
        let config =
            prepare_ini(&format!("extension={value}"), r"C:\old", r"C:\new", true).unwrap();
        assert_eq!(config.blocked, ["imagick"], "{value}");
    }
}

#[test]
fn imagick_inheritance_uses_the_single_managed_variable_for_non_ascii_paths() {
    let variable = r#"extension="${MENV_IMAGICK_DIR}\php_imagick.dll""#;
    for input in [
        variable,
        r#"extension="C:\旧版\ext\menv-imagick\php_imagick.dll""#,
    ] {
        let config = prepare_ini(input, r"C:\旧版", r"C:\新版", true).unwrap();
        assert!(config.blocked.is_empty());
        assert!(config.text.ends_with(variable));
        let read_back = prepare_ini(&config.text, r"C:\新版", r"C:\新版", false).unwrap();
        assert!(read_back.blocked.is_empty());
        assert_eq!(read_back.text, config.text);
        let ascii = prepare_ini(input, r"C:\旧版", r"C:\new", true).unwrap();
        assert!(ascii
            .text
            .ends_with(r#"extension="C:\new\ext\menv-imagick\php_imagick.dll""#));
    }
    for (input, module) in [
        (r#"extension="${OTHER_DIR}\php_imagick.dll""#, "imagick"),
        (r#"extension="${MENV_IMAGICK_DIR}\php_redis.dll""#, "redis"),
        (
            r#"extension="${menv_imagick_dir}\php_imagick.dll""#,
            "imagick",
        ),
        (
            r#"extension="${MENV_IMAGICK_DIR}/php_imagick.dll""#,
            "imagick",
        ),
        (
            r#"extension="\${MENV_IMAGICK_DIR}\php_imagick.dll""#,
            "imagick",
        ),
        (
            r#"extension='${MENV_IMAGICK_DIR}\php_imagick.dll'"#,
            "imagick",
        ),
    ] {
        let config = prepare_ini(input, r"C:\旧版", r"C:\新版", true).unwrap();
        assert_eq!(config.blocked, [module], "{input}");
    }
}

#[test]
fn a_custom_extension_dir_does_not_override_an_absolute_managed_imagick_path() {
    let ini = "extension_dir=plugins\nextension=curl\nextension=C:\\old\\ext\\menv-imagick\\php_imagick.dll";
    let inherited = prepare_ini(ini, r"C:\old", r"C:\new", true).unwrap();
    assert_eq!(inherited.blocked, ["curl"]);
    assert_eq!(inherited.external, ["curl", "imagick"]);
    assert_eq!(inherited.text, "extension_dir=plugins\nextension=curl\nextension=\"C:\\new\\ext\\menv-imagick\\php_imagick.dll\"");
    let relative = prepare_ini(
        "extension_dir=plugins\nextension=ext/menv-imagick/php_imagick.dll",
        r"C:\old",
        r"C:\new",
        true,
    )
    .unwrap();
    assert_eq!(relative.blocked, ["imagick"]);
}

#[test]
fn signed_imagick_migration_preserves_activation_and_reuses_existing_target_config() {
    use crate::php_extension_catalog::list_php_extensions;
    use PhpExtensionMigrationAction::*;
    let f = Fixture::new();
    let (_, spec) = f.store.latest(&f.source, "8.3.35", ARTIFACT).unwrap();
    let catalog = list_php_extensions().unwrap();
    let artifact = catalog
        .iter()
        .find(|a| a.name == "imagick" && a.matches("8.3", "nts", "x64", "vs16"))
        .unwrap();
    let classify =
        |config: &Config, fresh| extensions::classify("imagick", config, Some(artifact), fresh);
    let fresh = Some(("8.3.38", &spec));
    let from = r"C:\old";
    let to = r"C:\new";
    for (directive, enabled) in [
        (r"extension=ext\menv-imagick\php_imagick.dll", true),
        (r";extension=ext\menv-imagick\php_imagick.dll", false),
    ] {
        let config = prepare_ini(directive, from, to, true).unwrap();
        let migration = classify(&config, fresh);
        assert_eq!(migration.action, Migrate);
        assert_eq!(migration.enabled, enabled);
        assert_eq!(migration.artifact_id.as_ref(), Some(&artifact.artifact_id));
        assert!(migration.reason.contains("27 个 DLL") && migration.reason.contains("143 个"));
        assert!(
            migration.reason.contains(r"ext\menv-imagick") && migration.reason.contains("不覆盖")
        );
        for target in [from, to] {
            let target_config = prepare_ini(directive, from, target, false).unwrap();
            let reuse = classify(&target_config, None);
            assert_eq!(reuse.action, ReuseTarget);
            assert_eq!(reuse.enabled, enabled);
            assert_eq!(target_config.text, directive);
        }
    }
    for ini in [
        r"extension=php_imagick.dll",
        r"zend_extension=ext\menv-imagick\php_imagick.dll",
    ] {
        let config = prepare_ini(ini, from, to, true).unwrap();
        assert_eq!(classify(&config, fresh).action, Block);
    }
}

#[test]
fn unowned_imagick_directory_is_never_migrated_or_loaded_as_managed() {
    use PhpExtensionMigrationAction::*;
    let f = Fixture::new();
    let directory = Path::new(&f.source.root_path).join(r"ext\menv-imagick");
    let external = directory.join("unknown.dll");
    write(&external, b"not ours");
    let disabled = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    assert_eq!(disabled.extension_migrations.len(), 1);
    assert_eq!(disabled.extension_migrations[0].dll_name, "php_imagick.dll");
    assert_eq!(disabled.extension_migrations[0].action, KeepSource);
    assert!(!disabled.extension_migrations[0].enabled);
    assert_eq!(disabled.extension_migrations[0].artifact_id, None);
    write(&f.ini, r"extension=ext\menv-imagick\php_imagick.dll");
    let enabled = f.store.inspect(&f.source, Some(ARTIFACT), None).unwrap();
    assert_eq!(enabled.extension_migrations[0].action, Block);
    assert!(enabled.extension_migrations[0].enabled);
    assert!(f
        .store
        .apply(&f.source, None, &enabled, PLAN, &mut |_| panic!("unowned"))
        .is_err());
    assert!(!f.dest.exists());
    assert_eq!(fs::read(&external).unwrap(), b"not ours");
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
