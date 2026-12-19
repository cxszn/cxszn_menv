use super::*;
use cxszn_menv_core::application::{BackupSourceBinding, IniSaveOptions, PhpIniResult};
use cxszn_menv_core::ports::PhpIniStore;

const EDIT: &str = "; private draft\r\nextension=php_curl.dll\r\n";

#[test]
fn project_creation_is_separate_from_editing_php_and_rechecks_all_web_roots() {
    use crate::php_project_ini::project_store;
    use cxszn_menv_core::domain::{PhpIniProject, PhpSite};
    let f = Fixture::new();
    let base = f.root.join("shop");
    let public = base.join("public");
    std::fs::create_dir_all(&public).unwrap();
    std::fs::write(public.join("index.php"), "<?php").unwrap();
    let input = PhpIniProject {
        project_root: base.to_string_lossy().into_owned(),
        run_directory: "public".into(),
    };
    let snapshot = f.store.load().unwrap();
    let servers = crate::web_server::LocalServers::default();
    let client = f.root.join("client");
    let resolve = |context: &PhpIniProject, state: &EnvironmentSnapshot| {
        project_store(
            context,
            "external-php",
            state,
            &servers,
            &f.data_root,
            &client,
        )
    };
    let files = resolve(&input, &snapshot).unwrap();
    let id = &snapshot.runtimes[0].id;
    let read = f.service.read_php_ini(id.as_str(), &files).unwrap();
    assert!(read.path.is_none() && read.project.as_ref() == Some(&input));
    let target = base.join(".cxszn_menv").join("php.ini");
    assert!(!target.parent().unwrap().exists());
    assert_eq!(Path::new(&read.target_path), target);
    let template = read.template.unwrap();
    assert_eq!(template.content.as_bytes(), SOURCE_BYTES);
    let request = || ChangeRequest {
        action: ChangeAction::SaveIni,
        family: RuntimeFamily::Php,
        runtime_id: Some(id.clone()),
        target_runtime_id: None,
        idempotency_key: Uuid::new_v4().to_string(),
        actor: "desktop-ui".into(),
    };
    let create = f
        .service
        .plan_php_ini_save(request(), None, &template.content, &files)
        .unwrap();
    assert!(f
        .service
        .apply_php_ini_save(&create, None, &template.content, &files)
        .is_err());
    assert!(!target.parent().unwrap().exists());
    let token = f.service.issue_confirmation_token(&create).unwrap();
    std::fs::write(&f.source, "memory_limit=88M").unwrap();
    assert!(f
        .service
        .apply_php_ini_save(&create, Some(&token), &template.content, &files)
        .is_err());
    assert!(!target.exists());
    std::fs::write(&f.source, SOURCE_BYTES).unwrap();
    let created = f
        .service
        .apply_php_ini_save(&create, Some(&token), &template.content, &files)
        .unwrap();
    assert!(created.backup_path.is_none());
    assert_eq!(std::fs::read(&target).unwrap(), SOURCE_BYTES);
    let current = f.service.read_php_ini(id.as_str(), &files).unwrap();
    let edit = f
        .service
        .plan_php_ini_save(
            request(),
            Some(BackupSourceBinding {
                path: current.path.unwrap(),
                sha256: current.source_sha256.unwrap(),
            }),
            EDIT,
            &files,
        )
        .unwrap();
    let token = f.service.issue_confirmation_token(&edit).unwrap();
    let result = f
        .service
        .apply_php_ini_save(&edit, Some(&token), EDIT, &files)
        .unwrap();
    assert_eq!(
        std::fs::read(result.backup_path.unwrap()).unwrap(),
        SOURCE_BYTES
    );
    assert_eq!(std::fs::read(&target).unwrap(), EDIT.as_bytes());
    assert_eq!(std::fs::read(&f.source).unwrap(), SOURCE_BYTES);
    assert_eq!(
        f.store.load().unwrap().runtimes[0].ini,
        snapshot.runtimes[0].ini
    );
    for unsafe_directory in [".", "../", ".cxszn_menv"] {
        let mut unsafe_input = input.clone();
        unsafe_input.run_directory = unsafe_directory.into();
        assert!(resolve(&unsafe_input, &snapshot).is_err());
    }
    let mut overlap = snapshot.clone();
    overlap.php_sites.push(PhpSite {
        id: "other".into(),
        runtime_id: id.clone(),
        executable_path: snapshot.runtimes[0].executable_path.clone(),
        version: "8.5.11".into(),
        name: "other".into(),
        docroot: input.project_root.clone(),
        project: None,
        port: 8101,
        created_at: String::new(),
        updated_at: String::new(),
        binding_removed: false,
    });
    assert!(resolve(&input, &overlap).is_err());
}

#[test]
fn missing_version_uses_the_distribution_template_without_creating_a_file() {
    let f = Fixture::new();
    std::fs::remove_file(&f.source).unwrap();
    let template = f.source.with_file_name("php.ini-development");
    std::fs::write(&template, "[PHP]\nmemory_limit=150M\n").unwrap();
    let read = f.read().unwrap();
    assert!(read.path.is_none() && !f.source.exists());
    let source = read.template.unwrap();
    assert_eq!(source.path, template.to_str().unwrap());
    assert!(source.content.contains("memory_limit=150M"));
    assert!(source.content.contains("extension_dir"));
}

impl Fixture {
    fn files(&self) -> WindowsPhpIniBackupStore {
        WindowsPhpIniBackupStore {
            data_root: self.data_root.clone(),
        }
    }

    fn read(&self) -> Result<PhpIniResult, ApplicationError> {
        self.service.read_php_ini("external-php", &self.files())
    }

    fn edit(&self, read: &PhpIniResult, content: &str) -> Result<ChangePlan, ApplicationError> {
        self.plan_ini(
            read,
            content,
            IniSaveOptions {
                external_confirmed: true,
                ..IniSaveOptions::default()
            },
        )
    }

    fn plan_ini(
        &self,
        read: &PhpIniResult,
        content: &str,
        options: IniSaveOptions,
    ) -> Result<ChangePlan, ApplicationError> {
        self.service.plan_php_ini_save_with_options(
            ChangeRequest {
                action: ChangeAction::SaveIni,
                family: RuntimeFamily::Php,
                runtime_id: Some(RuntimeId::new("external-php").unwrap()),
                target_runtime_id: None,
                idempotency_key: Uuid::new_v4().to_string(),
                actor: "desktop-ui".into(),
            },
            read.path
                .clone()
                .zip(read.source_sha256.clone())
                .map(|(path, sha256)| BackupSourceBinding { path, sha256 }),
            content,
            &self.files(),
            options,
        )
    }
}

#[test]
fn approved_legacy_migration_backs_up_local_configuration_and_retires_the_legacy_file() {
    let f = Fixture::new();
    let executable = f.source.with_file_name("php.exe");
    let legacy = php_ini_path(&f.data_root, &executable).unwrap();
    std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    std::fs::write(&legacy, EDIT).unwrap();

    let read = f.read().unwrap();
    let prior = read.legacy.as_ref().unwrap();
    assert_eq!(Path::new(&prior.path), legacy);
    assert_eq!(prior.content, EDIT);
    assert_eq!(read.content.as_bytes(), SOURCE_BYTES);
    let options = IniSaveOptions {
        external_confirmed: false,
        legacy: Some(BackupSourceBinding {
            path: prior.path.clone(),
            sha256: prior.sha256.clone(),
        }),
    };
    assert!(matches!(
        f.plan_ini(&read, EDIT, options.clone()),
        Err(ApplicationError::ConfirmationRequired)
    ));
    assert!(matches!(
        f.edit(&read, EDIT),
        Err(ApplicationError::StateChanged)
    ));
    let plan = f
        .plan_ini(
            &read,
            EDIT,
            IniSaveOptions {
                external_confirmed: true,
                ..options
            },
        )
        .unwrap();
    assert!(matches!(
        f.service.apply_php_ini_save(&plan, None, EDIT, &f.files()),
        Err(ApplicationError::ConfirmationRequired)
    ));
    assert_eq!(std::fs::read(&f.source).unwrap(), SOURCE_BYTES);
    assert_eq!(std::fs::read(&legacy).unwrap(), EDIT.as_bytes());
    let token = confirmation(&f.service, &plan);
    let apply = || {
        f.service
            .apply_php_ini_save(&plan, Some(&token), EDIT, &f.files())
    };
    let result = apply().unwrap();
    assert_eq!(
        std::fs::read(result.backup_path.as_ref().unwrap()).unwrap(),
        SOURCE_BYTES
    );
    assert_eq!(std::fs::read(&f.source).unwrap(), EDIT.as_bytes());
    assert!(!legacy.exists());
    let archive = legacy.with_file_name(format!("php.ini.{}.bak", plan.plan_id));
    assert_eq!(std::fs::read(archive).unwrap(), EDIT.as_bytes());
    assert!(f.read().unwrap().legacy.is_none());
    assert_eq!(apply().unwrap(), result);
}

#[test]
fn edit_backs_up_local_configuration_and_replays_verified_save() {
    let f = Fixture::new();
    let ext = f.source.parent().unwrap().join("ext");
    std::fs::create_dir(&ext).unwrap();
    for name in [
        "php_Zip.DLL",
        "php_curl.dll",
        "php_xdebug-3.4.7-8.3-vs16-x86_64.dll",
        "other.dll",
        "php_bad;name.dll",
        "php_.dll",
    ] {
        std::fs::write(ext.join(name), []).unwrap();
    }
    std::fs::create_dir(ext.join("php_directory.dll")).unwrap();
    let read = f.read().unwrap();
    assert_eq!(
        read.extensions,
        [
            "php_curl.dll",
            "php_xdebug-3.4.7-8.3-vs16-x86_64.dll",
            "php_Zip.DLL"
        ]
    );
    assert_eq!(Path::new(&read.extension_dir), ext);
    assert_eq!(read.content.as_bytes(), SOURCE_BYTES);
    assert!(!f.data_root.exists());
    let plan = f.edit(&read, EDIT).unwrap();
    assert!(!serde_json::to_string(&plan)
        .unwrap()
        .contains("private draft"));
    let token = confirmation(&f.service, &plan);
    let save = |content| {
        f.service
            .apply_php_ini_save(&plan, Some(&token), content, &f.files())
    };
    assert!(matches!(
        f.service.apply_change(&plan, Some(&token)),
        Err(ApplicationError::UnsupportedChangeAction)
    ));
    assert!(matches!(
        f.service.apply_php_ini_save(&plan, None, EDIT, &f.files()),
        Err(ApplicationError::ConfirmationRequired)
    ));
    assert!(matches!(
        save("another draft"),
        Err(ApplicationError::PlanTampered)
    ));
    assert!(!f.data_root.exists());
    let info = save(EDIT).unwrap();
    assert_eq!(info.path, read.target_path);
    assert_eq!(
        std::fs::read(info.backup_path.as_ref().unwrap()).unwrap(),
        SOURCE_BYTES
    );
    assert_eq!(std::fs::read(&f.source).unwrap(), EDIT.as_bytes());
    assert_eq!(save(EDIT).unwrap(), info);
    assert_eq!(
        f.service.get_environment_state().unwrap().operations.len(),
        1
    );
    let reread = f.read().unwrap();
    assert_eq!(reread.content, EDIT);
    assert_eq!(reread.path, Some(info.path.clone()));
    assert_eq!(f.plan().backup_source.unwrap().path, info.path);
    let second = f.edit(&reread, "extension=php_zip.dll").unwrap();
    let updated = f
        .service
        .apply_php_ini_save(
            &second,
            Some(&confirmation(&f.service, &second)),
            "extension=php_zip.dll",
            &f.files(),
        )
        .unwrap();
    assert_eq!(
        std::fs::read(updated.backup_path.unwrap()).unwrap(),
        EDIT.as_bytes()
    );
    assert_eq!(f.read().unwrap().content, "extension=php_zip.dll");
    assert!(matches!(save(EDIT), Err(ApplicationError::StateChanged)));
}

#[test]
fn edit_rejects_drift_before_planning_confirmation_and_apply_without_writes() {
    let f = Fixture::new();
    let read = f.read().unwrap();
    let plan = f.edit(&read, EDIT).unwrap();
    let token = confirmation(&f.service, &plan);
    std::fs::write(&f.source, b"changed").unwrap();
    assert!(matches!(
        f.edit(&read, EDIT),
        Err(ApplicationError::StateChanged)
    ));
    assert!(matches!(
        f.service.validate_php_ini_save_plan(&plan, &f.files()),
        Err(ApplicationError::StateChanged)
    ));
    assert!(matches!(
        f.service
            .apply_php_ini_save(&plan, Some(&token), EDIT, &f.files()),
        Err(ApplicationError::StateChanged)
    ));
    assert!(!f.data_root.exists());
    assert_eq!(std::fs::read(&f.source).unwrap(), b"changed");
}

#[test]
fn edit_without_source_never_overwrites_an_unexpected_target() {
    let f = Fixture::new();
    std::fs::remove_file(&f.source).unwrap();
    let read = f.read().unwrap();
    assert!(read.path.is_none() && read.source_sha256.is_none() && read.content.is_empty());
    assert!(read.extensions.is_empty());
    let plan = f.edit(&read, EDIT).unwrap();
    assert!(plan.backup_source.is_none());
    let saved = f
        .service
        .apply_php_ini_save(
            &plan,
            Some(&confirmation(&f.service, &plan)),
            EDIT,
            &f.files(),
        )
        .unwrap();
    assert!(saved.backup_path.is_none());
    assert_eq!(Path::new(&saved.path), f.source);
    assert!(!f.data_root.join("backups").exists());
    let exe = f.source.with_file_name("php.exe");
    assert!(f
        .files()
        .publish(&exe, &Uuid::new_v4().to_string(), None, b"other")
        .is_err());
    assert_eq!(f.read().unwrap().content, EDIT);
}

#[test]
fn edit_rejects_lossy_oversized_binary_or_forged_configuration() {
    let f = Fixture::new();
    let read = f.read().unwrap();
    assert!(f.edit(&read, "a\0b").is_err());
    assert!(f
        .edit(&read, &"a".repeat(MAX_INI_BYTES as usize + 1))
        .is_err());
    let mut plan = f.edit(&read, EDIT).unwrap();
    plan.ini_save.as_mut().unwrap().target_path =
        f.root.join("global.ini").to_string_lossy().into_owned();
    assert_ne!(plan.plan_hash, hash_plan(&plan).unwrap());
    plan.plan_hash = hash_plan(&plan).unwrap();
    assert!(f
        .service
        .apply_php_ini_save(
            &plan,
            Some(&confirmation(&f.service, &plan)),
            EDIT,
            &f.files()
        )
        .is_err());
    for bytes in [
        vec![255, 254],
        vec![0, 1, 0],
        vec![b'x'; MAX_INI_BYTES as usize + 1],
    ] {
        std::fs::write(&f.source, bytes).unwrap();
        assert!(f.read().is_err());
    }
    assert!(!f.data_root.exists());
}

#[test]
fn edit_state_failure_retains_backup_and_reports_incomplete_publication() {
    let f = Fixture::new();
    let read = f.read().unwrap();
    let plan = f.edit(&read, EDIT).unwrap();
    f.store.fail_next_save.store(true, Ordering::SeqCst);
    let result = f.service.apply_php_ini_save(
        &plan,
        Some(&confirmation(&f.service, &plan)),
        EDIT,
        &f.files(),
    );
    assert!(matches!(
        result,
        Err(ApplicationError::Port(
            PortError::IniRecoveryRequired { .. }
        ))
    ));
    assert_eq!(std::fs::read(&f.source).unwrap(), EDIT.as_bytes());
    assert_eq!(
        std::fs::read(f.files().get_backup(&plan.plan_id).unwrap().path).unwrap(),
        SOURCE_BYTES
    );
    assert_eq!(f.read().unwrap().content, EDIT);
    assert!(f
        .service
        .get_environment_state()
        .unwrap()
        .operations
        .is_empty());
}

#[test]
fn edit_stage_conflict_preserves_unrelated_file_and_reports_the_retained_backup() {
    let f = Fixture::new();
    let read = f.read().unwrap();
    let plan = f.edit(&read, EDIT).unwrap();
    let parent = Path::new(&read.target_path).parent().unwrap();
    let id = Uuid::parse_str(&plan.plan_id).unwrap();
    let stage = parent.join(format!("{}.php.ini.tmp", id.simple()));
    std::fs::write(&stage, b"other writer").unwrap();
    let result = f.service.apply_php_ini_save(
        &plan,
        Some(&confirmation(&f.service, &plan)),
        EDIT,
        &f.files(),
    );
    let Err(ApplicationError::Port(PortError::BackupRecoveryRequired { backup_path })) = result
    else {
        panic!("expected an actionable backup recovery error");
    };
    assert_eq!(std::fs::read(backup_path).unwrap(), SOURCE_BYTES);
    assert_eq!(std::fs::read(&stage).unwrap(), b"other writer");
    assert_eq!(std::fs::read(&read.target_path).unwrap(), SOURCE_BYTES);
    assert!(f
        .service
        .get_environment_state()
        .unwrap()
        .operations
        .is_empty());
}

#[test]
fn approved_edit_cannot_publish_after_local_source_changes_or_reuse_a_different_plan() {
    let f = Fixture::new();
    let read = f.read().unwrap();
    let original = f.edit(&read, EDIT).unwrap();
    let first = f
        .service
        .apply_php_ini_save(
            &original,
            Some(&confirmation(&f.service, &original)),
            EDIT,
            &f.files(),
        )
        .unwrap();
    let local = f.read().unwrap();
    let mut second = f.edit(&local, "memory_limit=512M").unwrap();
    let approved = confirmation(&f.service, &second);
    std::fs::write(&first.path, b"other edit").unwrap();
    assert!(matches!(
        f.service
            .apply_php_ini_save(&second, Some(&approved), "memory_limit=512M", &f.files()),
        Err(ApplicationError::StateChanged)
    ));
    second.request.idempotency_key = original.request.idempotency_key;
    second.plan_hash = hash_plan(&second).unwrap();
    assert!(matches!(
        f.service.apply_php_ini_save(
            &second,
            Some(&confirmation(&f.service, &second)),
            "memory_limit=512M",
            &f.files(),
        ),
        Err(ApplicationError::IdempotencyConflict)
    ));
    assert_eq!(std::fs::read(first.path).unwrap(), b"other edit");
    assert_eq!(
        f.service.get_environment_state().unwrap().operations.len(),
        1
    );
}
