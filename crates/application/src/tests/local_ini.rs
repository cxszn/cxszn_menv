use super::*;
use cxszn_menv_domain::PhpIniProject;
use cxszn_menv_ports::{IniBackupArtifact, PhpIniBackupStore, PhpIniStore};

const LOCAL: &str = "php/php.ini";
const PROJECT: &str = r"C:\site\.cxszn_menv\php.ini";
const DEVELOPMENT: &str = "php/php.ini-development";
const OLD: &str = "appdata/php.ini";
const ORIGINAL: &str = "; installed\r\nmemory_limit=128M\r\n";
const LEGACY: &str = "; old settings\r\nmemory_limit=512M\r\n";

#[derive(Default)]
struct Files {
    project: Option<PhpIniProject>,
    template: Option<(&'static str, &'static str)>,
    local: Mutex<Option<Vec<u8>>>,
    old: Mutex<Option<Vec<u8>>>,
    backup: Mutex<Option<Vec<u8>>>,
    retired: Mutex<Option<Vec<u8>>>,
    retire_error: Option<PortError>,
}

impl PhpIniBackupStore for Files {
    fn source_path(
        &self,
        exe: &Path,
        detected: Option<&str>,
    ) -> Result<Option<PathBuf>, PortError> {
        assert_eq!(detected, None, "do not fall back to a system-wide php.ini");
        let path = self.target_path(exe)?;
        Ok(self.local.lock().unwrap().as_ref().map(|_| path))
    }

    fn read_source(&self, path: &Path) -> Result<Vec<u8>, PortError> {
        let file = match path.to_str().unwrap() {
            LOCAL | PROJECT => &self.local,
            OLD => &self.old,
            _ => panic!("unexpected read"),
        };
        Ok(file.lock().unwrap().clone().unwrap())
    }

    fn create_backup(&self, id: &str, contents: &[u8]) -> Result<IniBackupArtifact, PortError> {
        assert!(self
            .backup
            .lock()
            .unwrap()
            .replace(contents.to_vec())
            .is_none());
        self.get_backup(id)
    }

    fn get_backup(&self, id: &str) -> Result<IniBackupArtifact, PortError> {
        Ok(IniBackupArtifact {
            path: id.into(),
            sha256: hash_bytes(self.backup.lock().unwrap().as_ref().unwrap()),
        })
    }
}

impl PhpIniStore for Files {
    fn project(&self) -> Option<&PhpIniProject> {
        self.project.as_ref()
    }

    fn template(&self, _: &Path) -> Result<Option<(PathBuf, String)>, PortError> {
        assert!(self.local.lock().unwrap().is_none());
        Ok(self
            .template
            .map(|(path, content)| (path.into(), content.into())))
    }

    fn legacy_path(&self, _: &Path) -> Result<Option<PathBuf>, PortError> {
        assert!(self.project.is_none());
        Ok(self.old.lock().unwrap().as_ref().map(|_| OLD.into()))
    }

    fn retire_legacy(&self, _: &Path, _: &str, expected: &[u8]) -> Result<(), PortError> {
        let mut old = self.old.lock().unwrap();
        assert_eq!(old.as_deref(), Some(expected));
        assert!(self.local.lock().unwrap().is_some());
        if let Some(error) = &self.retire_error {
            return Err(error.clone());
        }
        *self.retired.lock().unwrap() = old.take();
        Ok(())
    }

    fn target_path(&self, _: &Path) -> Result<PathBuf, PortError> {
        Ok(if self.project.is_some() {
            PROJECT
        } else {
            LOCAL
        }
        .into())
    }

    fn exists(&self, path: &Path) -> Result<bool, PortError> {
        assert_eq!(path, Path::new(LOCAL));
        Ok(self.local.lock().unwrap().is_some())
    }

    fn extensions(&self, _: &Path) -> Result<Vec<String>, PortError> {
        Ok(vec![])
    }

    fn publish(
        &self,
        _: &Path,
        _: &str,
        expected: Option<&[u8]>,
        content: &[u8],
    ) -> Result<(), PortError> {
        let mut local = self.local.lock().unwrap();
        assert_eq!(local.as_deref(), expected);
        assert_eq!(self.backup.lock().unwrap().as_deref(), expected);
        *local = Some(content.to_vec());
        Ok(())
    }
}

fn fixture(ownership: Ownership) -> (Orchestrator<TestEnvironmentStore>, ChangeRequest) {
    let mut snapshot = test_snapshot();
    let runtime = &mut snapshot.runtimes[0];
    runtime.ownership = ownership;
    runtime.executable_path = "php/php.exe".into();
    runtime.ini.path = Some("global/php.ini".into());
    let request = ChangeRequest {
        action: ChangeAction::SaveIni,
        family: RuntimeFamily::Php,
        runtime_id: Some(runtime.id.clone()),
        target_runtime_id: None,
        idempotency_key: "save-local".into(),
        actor: "desktop-ui".into(),
    };
    (
        Orchestrator::new(TestEnvironmentStore {
            snapshot: Arc::new(Mutex::new(snapshot)),
        }),
        request,
    )
}

#[test]
fn external_php_needs_separate_approval_before_creating_an_ini() {
    for ownership in [Ownership::Manual, Ownership::DetectedUnmanaged] {
        let (service, request) = fixture(ownership);
        let files = Files::default();
        assert_eq!(
            service.plan_php_ini_save(request.clone(), None, ORIGINAL, &files),
            Err(ApplicationError::ConfirmationRequired)
        );
        let mut plan = service
            .plan_php_ini_save_with_options(
                request,
                None,
                ORIGINAL,
                &files,
                IniSaveOptions {
                    external_confirmed: true,
                    legacy: None,
                },
            )
            .unwrap();
        assert!(plan.ini_save.as_ref().unwrap().external);
        let token = service.issue_confirmation_token(&plan).unwrap();
        plan.ini_save.as_mut().unwrap().external = false;
        assert_ne!(hash_plan(&plan).unwrap(), plan.plan_hash);
        plan.plan_hash = hash_plan(&plan).unwrap();
        assert_eq!(
            service.validate_php_ini_save_plan(&plan, &files),
            Err(ApplicationError::PlanTampered)
        );
        assert_eq!(
            service.apply_php_ini_save(&plan, Some(&token), ORIGINAL, &files),
            Err(ApplicationError::ConfirmationInvalid)
        );
        assert!(files.local.lock().unwrap().is_none());
    }
}

fn binding(path: &str, content: &str) -> BackupSourceBinding {
    BackupSourceBinding {
        path: path.into(),
        sha256: hash_bytes(content.as_bytes()),
    }
}

fn project_files() -> Files {
    Files {
        project: Some(PhpIniProject {
            project_root: r"C:\site".into(),
            run_directory: "public".into(),
        }),
        template: Some((LOCAL, ORIGINAL)),
        ..Files::default()
    }
}

#[test]
fn project_ini_creation_requires_the_reviewed_version_and_preserves_the_runtime() {
    let (service, request) = fixture(Ownership::Manual);
    let before = service.get_environment_state().unwrap();
    let mut files = project_files();
    let read = service.read_php_ini("php-8.3-x64", &files).unwrap();
    assert_eq!(read.project, files.project);
    assert_eq!(read.target_path, PROJECT);
    assert!(read.legacy.is_none());
    let template = read.template.unwrap();
    assert_eq!(template.path, LOCAL);
    assert_eq!(template.content, ORIGINAL);
    assert_eq!(template.sha256, hash_bytes(ORIGINAL.as_bytes()));
    let plan = |files: &Files, text| service.plan_php_ini_save(request.clone(), None, text, files);
    assert!(plan(&files, "").is_err());
    assert!(plan(&files, LEGACY).is_err());
    for invalid in [
        options(),
        IniSaveOptions {
            external_confirmed: true,
            legacy: None,
        },
    ] {
        assert_eq!(
            service.plan_php_ini_save_with_options(
                request.clone(),
                None,
                ORIGINAL,
                &files,
                invalid
            ),
            Err(ApplicationError::PlanTampered)
        );
    }
    let approved = plan(&files, ORIGINAL).unwrap();
    let save = approved.ini_save.as_ref().unwrap();
    assert_eq!(save.project, files.project);
    assert!(!save.external);
    assert_eq!(save.template, Some(binding(LOCAL, ORIGINAL)));
    let token = service.issue_confirmation_token(&approved).unwrap();
    let mut altered = approved.clone();
    altered
        .ini_save
        .as_mut()
        .unwrap()
        .project
        .as_mut()
        .unwrap()
        .run_directory = "web".into();
    altered.plan_hash = hash_plan(&altered).unwrap();
    assert_eq!(
        service.apply_php_ini_save(&altered, Some(&token), ORIGINAL, &files),
        Err(ApplicationError::ConfirmationInvalid)
    );
    altered = approved.clone();
    altered.ini_save.as_mut().unwrap().template = None;
    altered.plan_hash = hash_plan(&altered).unwrap();
    assert_eq!(
        service.validate_php_ini_save_plan(&altered, &files),
        Err(ApplicationError::PlanTampered)
    );
    let apply =
        |files: &Files| service.apply_php_ini_save(&approved, Some(&token), ORIGINAL, files);
    assert_eq!(
        service.apply_php_ini_save(&approved, None, ORIGINAL, &files),
        Err(ApplicationError::ConfirmationRequired)
    );
    assert!(apply(&Files::default()).is_err());
    files.project.as_mut().unwrap().run_directory = "web".into();
    assert!(apply(&files).is_err());
    files.project.as_mut().unwrap().run_directory = "public".into();
    for changed in [None, Some((LOCAL, LEGACY)), Some((OLD, ORIGINAL))] {
        files.template = changed;
        assert_eq!(
            service.validate_php_ini_save_plan(&approved, &files),
            Err(ApplicationError::StateChanged)
        );
        assert_eq!(apply(&files), Err(ApplicationError::StateChanged));
    }
    files.template = None;
    assert!(plan(&files, "").is_err());
    assert!(files.local.lock().unwrap().is_none());
    files.template = Some((LOCAL, ORIGINAL));
    let result = apply(&files).unwrap();
    assert_eq!(result.path, PROJECT);
    assert!(result.backup_path.is_none());
    files.template = None;
    assert_eq!(apply(&files).unwrap(), result);
    let after = service.get_environment_state().unwrap();
    assert_eq!(after.runtimes, before.runtimes);
    assert_eq!(after.path_lease, before.path_lease);
    assert_eq!(after.operations.len(), 1);
}

#[test]
fn project_edits_back_up_the_project_only_and_replay_checks_the_result() {
    let (service, request) = fixture(Ownership::DetectedUnmanaged);
    let files = Files {
        local: Mutex::new(Some(ORIGINAL.into())),
        old: Mutex::new(Some(LEGACY.into())),
        template: None,
        ..project_files()
    };
    let read = service.read_php_ini("php-8.3-x64", &files).unwrap();
    assert_eq!(read.path.as_deref(), Some(PROJECT));
    assert!(read.template.is_none() && read.legacy.is_none());
    assert_eq!(
        service.plan_php_ini_save(request.clone(), None, ORIGINAL, &files),
        Err(ApplicationError::StateChanged)
    );
    let plan = service
        .plan_php_ini_save(request, Some(binding(PROJECT, ORIGINAL)), "edited", &files)
        .unwrap();
    assert!(plan.ini_save.as_ref().unwrap().template.is_none());
    let token = service.issue_confirmation_token(&plan).unwrap();
    let apply = || service.apply_php_ini_save(&plan, Some(&token), "edited", &files);
    *files.local.lock().unwrap() = Some(LEGACY.into());
    assert_eq!(apply(), Err(ApplicationError::StateChanged));
    assert!(files.backup.lock().unwrap().is_none());
    *files.local.lock().unwrap() = Some(ORIGINAL.into());
    let result = apply().unwrap();
    assert!(result.backup_path.is_some());
    assert_eq!(apply().unwrap(), result);
    assert_eq!(
        files.backup.lock().unwrap().as_deref(),
        Some(ORIGINAL.as_bytes())
    );
    assert_eq!(
        files.old.lock().unwrap().as_deref(),
        Some(LEGACY.as_bytes())
    );
    *files.local.lock().unwrap() = None;
    assert_eq!(apply(), Err(ApplicationError::StateChanged));
}

#[test]
fn version_creation_binds_only_the_selected_template_and_keeps_old_plan_shape() {
    let (service, request) = fixture(Ownership::Managed);
    let mut files = Files {
        template: Some((DEVELOPMENT, ORIGINAL)),
        ..Files::default()
    };
    let read = service.read_php_ini("php-8.3-x64", &files).unwrap();
    assert!(read.project.is_none());
    assert_eq!(read.template.unwrap().path, DEVELOPMENT);
    for text in ["", "custom"] {
        let plan = service
            .plan_php_ini_save(request.clone(), None, text, &files)
            .unwrap();
        let json = serde_json::to_value(&plan).unwrap();
        let save = &json["iniSave"];
        assert!(save.get("template").is_none() && save.get("project").is_none());
        assert_eq!(serde_json::from_value::<ChangePlan>(json).unwrap(), plan);
    }
    let plan = service
        .plan_php_ini_save(request, None, ORIGINAL, &files)
        .unwrap();
    assert_eq!(
        plan.ini_save.as_ref().unwrap().template,
        Some(binding(DEVELOPMENT, ORIGINAL))
    );
    let token = service.issue_confirmation_token(&plan).unwrap();
    assert!(service
        .apply_php_ini_save(&plan, Some(&token), ORIGINAL, &project_files())
        .is_err());
    files.template = Some((DEVELOPMENT, LEGACY));
    assert_eq!(
        service.apply_php_ini_save(&plan, Some(&token), ORIGINAL, &files),
        Err(ApplicationError::StateChanged)
    );
    assert!(files.local.lock().unwrap().is_none());
}

fn options() -> IniSaveOptions {
    IniSaveOptions {
        external_confirmed: false,
        legacy: Some(binding(OLD, LEGACY)),
    }
}

fn conflict() -> Files {
    Files {
        local: Mutex::new(Some(ORIGINAL.into())),
        old: Mutex::new(Some(LEGACY.into())),
        ..Files::default()
    }
}

#[test]
fn legacy_requires_an_explicit_choice_and_binds_both_files_until_apply() {
    let (service, request) = fixture(Ownership::Managed);
    let files = conflict();
    let read = service.read_php_ini("php-8.3-x64", &files).unwrap();
    assert_eq!(read.content, ORIGINAL);
    assert_eq!(read.path.as_deref(), Some(LOCAL));
    let old = read.legacy.unwrap();
    assert_eq!(old.path, OLD);
    assert_eq!(old.content, LEGACY);
    assert_eq!(old.sha256, hash_bytes(LEGACY.as_bytes()));
    let source = Some(binding(LOCAL, ORIGINAL));
    let plan = |text, opts| {
        service.plan_php_ini_save_with_options(request.clone(), source.clone(), text, &files, opts)
    };
    assert_eq!(
        plan(LEGACY, IniSaveOptions::default()),
        Err(ApplicationError::StateChanged)
    );
    assert!(plan("unreviewed draft", options()).is_err());
    let approved = plan(LEGACY, options()).unwrap();
    let json = serde_json::to_string(&approved).unwrap();
    assert!(!json.contains("old settings") && !json.contains("installed"));
    let token = service.issue_confirmation_token(&approved).unwrap();
    let mut forged = approved.clone();
    forged.ini_save.as_mut().unwrap().legacy = None;
    assert_ne!(hash_plan(&forged).unwrap(), approved.plan_hash);
    for file in [&files.old, &files.local] {
        let original = file.lock().unwrap().replace(b"changed".to_vec());
        assert_eq!(plan(LEGACY, options()), Err(ApplicationError::StateChanged));
        assert_eq!(
            service.validate_php_ini_save_plan(&approved, &files),
            Err(ApplicationError::StateChanged)
        );
        assert_eq!(
            service.apply_php_ini_save(&approved, Some(&token), LEGACY, &files),
            Err(ApplicationError::StateChanged)
        );
        *file.lock().unwrap() = original;
    }
    assert!(files.backup.lock().unwrap().is_none());
    assert!(files.retired.lock().unwrap().is_none());
}

#[test]
fn only_overwriting_the_installed_ini_creates_a_backup_and_replay_never_retires_twice() {
    for (current, selected) in [
        (Some(ORIGINAL), LEGACY),
        (Some(ORIGINAL), ORIGINAL),
        (None, LEGACY),
    ] {
        let (service, request) = fixture(Ownership::Managed);
        let files = conflict();
        *files.local.lock().unwrap() = current.map(Vec::from);
        let plan = service
            .plan_php_ini_save_with_options(
                request,
                current.map(|value| binding(LOCAL, value)),
                selected,
                &files,
                options(),
            )
            .unwrap();
        let token = service.issue_confirmation_token(&plan).unwrap();
        let apply = || service.apply_php_ini_save(&plan, Some(&token), selected, &files);
        let result = apply().unwrap();
        assert_eq!(
            files.local.lock().unwrap().as_deref(),
            Some(selected.as_bytes())
        );
        assert_eq!(
            files.backup.lock().unwrap().as_deref(),
            current
                .filter(|&value| value != selected)
                .map(str::as_bytes)
        );
        assert_eq!(
            files.retired.lock().unwrap().as_deref(),
            Some(LEGACY.as_bytes())
        );
        assert!(service
            .read_php_ini("php-8.3-x64", &files)
            .unwrap()
            .legacy
            .is_none());
        service.validate_php_ini_save_plan(&plan, &files).unwrap();
        assert_eq!(apply().unwrap(), result);
        let state = service.get_environment_state().unwrap();
        assert_eq!(state.operations.len(), 1);
        assert_eq!(state.runtimes[0].ini.path.as_deref(), Some(LOCAL));
        assert_eq!(
            state.runtimes[0].ini.source,
            cxszn_menv_domain::RuntimeIniSource::Explicit
        );
        assert!(!serde_json::to_string(&state)
            .unwrap()
            .contains("old settings"));
        *files.old.lock().unwrap() = Some(LEGACY.into());
        assert_eq!(apply(), Err(ApplicationError::StateChanged));
    }
}

#[test]
fn retirement_failure_keeps_both_copies_and_never_records_success() {
    let (service, request) = fixture(Ownership::Managed);
    let mut files = Files {
        retire_error: Some(PortError::Platform("locked".into())),
        ..conflict()
    };
    let plan = service
        .plan_php_ini_save_with_options(
            request,
            Some(binding(LOCAL, ORIGINAL)),
            LEGACY,
            &files,
            options(),
        )
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    assert!(matches!(
        service.apply_php_ini_save(&plan, Some(&token), LEGACY, &files),
        Err(ApplicationError::Port(
            PortError::IniRecoveryRequired { .. }
        ))
    ));
    assert_eq!(
        files.local.lock().unwrap().as_deref(),
        Some(LEGACY.as_bytes())
    );
    assert_eq!(
        files.backup.lock().unwrap().as_deref(),
        Some(ORIGINAL.as_bytes())
    );
    assert_eq!(
        files.old.lock().unwrap().as_deref(),
        Some(LEGACY.as_bytes())
    );
    assert!(service
        .get_environment_state()
        .unwrap()
        .operations
        .is_empty());

    let retry = service
        .plan_php_ini_save_with_options(
            plan.request.clone(),
            Some(binding(LOCAL, LEGACY)),
            LEGACY,
            &files,
            options(),
        )
        .unwrap();
    let token = service.issue_confirmation_token(&retry).unwrap();
    let retained = PortError::IniRecoveryRequired {
        path: "appdata/retained.bak".into(),
    };
    files.retire_error = Some(retained.clone());
    assert_eq!(
        service.apply_php_ini_save(&retry, Some(&token), LEGACY, &files),
        Err(retained.into())
    );
    files.retire_error = None;
    service
        .apply_php_ini_save(&retry, Some(&token), LEGACY, &files)
        .unwrap();
    assert_eq!(
        files.backup.lock().unwrap().as_deref(),
        Some(ORIGINAL.as_bytes())
    );
}

#[test]
fn explicit_backup_ignores_detected_global_ini() {
    let (service, mut request) = fixture(Ownership::Managed);
    request.action = ChangeAction::BackupIni;
    let mut plan = service.plan_change(request).unwrap();
    assert!(service
        .bind_php_ini_backup_source(&mut plan, &Files::default())
        .is_err());
    let files = conflict();
    service
        .bind_php_ini_backup_source(&mut plan, &files)
        .unwrap();
    assert_eq!(plan.backup_source, Some(binding(LOCAL, ORIGINAL)));
    let token = service.issue_confirmation_token(&plan).unwrap();
    service
        .apply_php_ini_backup(&plan, Some(&token), &files)
        .unwrap();
    assert_eq!(
        files.backup.lock().unwrap().as_deref(),
        Some(ORIGINAL.as_bytes())
    );
    assert!(files.retired.lock().unwrap().is_none());
}
