use super::*;
use cxszn_menv_domain::{PhpExtensionAction, PhpExtensionBinding, PhpSite};
use cxszn_menv_ports::PhpExtensionStore;
use std::sync::atomic::{AtomicUsize, Ordering};

#[derive(Default)]
struct Files {
    imagick: bool,
    writes: AtomicUsize,
    changed: bool,
    outside: bool,
    skip_commit: bool,
}

impl PhpExtensionStore for Files {
    fn inspect(
        &self,
        runtime: &RuntimeRecord,
        sites: &[PhpSite],
        action: PhpExtensionAction,
        artifact_id: &str,
    ) -> Result<PhpExtensionBinding, PortError> {
        if action == PhpExtensionAction::Uninstall && !sites.is_empty() {
            return Err(PortError::InvalidPath("网站配置仍在使用此扩展".into()));
        }
        Ok(PhpExtensionBinding {
            action,
            artifact_id: artifact_id.into(),
            name: if self.imagick { "imagick" } else { "example" }.into(),
            version: "2.0".into(),
            previous_version: (action == PhpExtensionAction::Upgrade).then(|| "1.0".into()),
            dll_path: if self.outside {
                r"C:\other\ext\php_example.dll"
            } else if self.imagick {
                r"C:\php\ext\menv-imagick\php_imagick.dll"
            } else {
                r"C:\php\ext\php_example.dll"
            }
            .into(),
            php_build: "8.3-nts-x64".into(),
            source_identity: if self.changed { "changed" } else { "original" }.into(),
            sha256: "1".repeat(64),
            runtime_file_count: self.imagick.then_some(169),
            root_file_count: self.imagick.then_some(27),
            bundle_sha256: self.imagick.then(|| "2".repeat(64)),
            size: if action == PhpExtensionAction::Uninstall {
                0
            } else {
                8192
            },
            manual: runtime.ownership == Ownership::Manual,
        })
    }

    fn apply(
        &self,
        _: &RuntimeRecord,
        _: &[PhpSite],
        _: &PhpExtensionBinding,
        _: &str,
        commit: &mut dyn FnMut() -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        self.writes.fetch_add(1, Ordering::Relaxed);
        if self.skip_commit {
            return Ok(());
        }
        commit()
    }
}

fn fixture() -> (Orchestrator<TestEnvironmentStore>, ChangeRequest) {
    let mut snapshot = test_snapshot();
    let php = &mut snapshot.runtimes[0];
    php.id = RuntimeId::windows_php(&php.executable_path).unwrap();
    let request = ChangeRequest {
        action: ChangeAction::ManagePhpExtension,
        family: RuntimeFamily::Php,
        runtime_id: Some(php.id.clone()),
        target_runtime_id: None,
        idempotency_key: Uuid::new_v4().to_string(),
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
fn imagick_is_bound_to_its_private_payload_and_approved_files() {
    let (service, request) = fixture();
    let files = Files {
        imagick: true,
        ..Default::default()
    };
    let plan = service
        .plan_php_extension(
            request,
            PhpExtensionAction::Install,
            "imagick",
            true,
            &files,
        )
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    let mut changed = plan.clone();
    changed.php_extension.as_mut().unwrap().runtime_file_count = Some(1);
    assert!(service
        .apply_php_extension(&changed, Some(&token), &files)
        .is_err());
    assert_eq!(files.writes.load(Ordering::Relaxed), 0);
    service
        .apply_php_extension(&plan, Some(&token), &files)
        .unwrap();
}

#[test]
fn extension_changes_require_approval_and_record_once_without_changing_php_or_path() {
    for action in [
        PhpExtensionAction::Install,
        PhpExtensionAction::Upgrade,
        PhpExtensionAction::Uninstall,
    ] {
        let (service, request) = fixture();
        let files = Files::default();
        let before = service.store.load().unwrap();
        assert_eq!(
            service.plan_change(request.clone()),
            Err(ApplicationError::UnsupportedChangeAction)
        );
        assert_eq!(
            service.plan_php_extension(request.clone(), action, "example", false, &files),
            Err(ApplicationError::ConfirmationRequired)
        );
        let plan = service
            .plan_php_extension(request.clone(), action, "example", true, &files)
            .unwrap();
        assert!(plan.php_extension.as_ref().unwrap().manual);
        assert_eq!(
            serde_json::from_value::<ChangePlan>(serde_json::to_value(&plan).unwrap()).unwrap(),
            plan
        );
        service
            .validate_php_extension_approval(&plan, &files)
            .unwrap();
        let token = service.issue_confirmation_token(&plan).unwrap();
        assert_eq!(
            service.apply_change(&plan, Some(&token)),
            Err(ApplicationError::UnsupportedChangeAction)
        );
        assert_eq!(
            service.apply_php_extension(&plan, None, &files),
            Err(ApplicationError::ConfirmationRequired)
        );
        let receipt = service
            .apply_php_extension(&plan, Some(&token), &files)
            .unwrap();
        assert_eq!(
            service
                .apply_php_extension(&plan, Some(&token), &files)
                .unwrap(),
            receipt
        );
        let other = service
            .plan_php_extension(request, action, "example", true, &files)
            .unwrap();
        let other_token = service.issue_confirmation_token(&other).unwrap();
        assert_eq!(
            service.apply_php_extension(&other, Some(&other_token), &files),
            Err(ApplicationError::IdempotencyConflict)
        );
        assert_eq!(files.writes.load(Ordering::Relaxed), 1);
        let after = service.store.load().unwrap();
        assert_eq!(after.runtimes, before.runtimes);
        assert_eq!(after.path_lease, before.path_lease);
        assert_eq!(after.operations.len(), 1);
        assert_eq!(
            after.operations[0].plan_hash.as_ref(),
            Some(&plan.plan_hash)
        );
        assert_eq!(
            after.operations[0].action,
            EnvironmentChangeAction::ManagePhpExtension
        );
    }
}

#[test]
fn extension_plan_rejects_detection_missing_managed_install_evidence_and_foreign_paths() {
    let (service, request) = fixture();
    let id = request.runtime_id.as_ref().unwrap();
    let files = Files::default();
    let plan = |files: &Files| {
        service.plan_php_extension(
            request.clone(),
            PhpExtensionAction::Install,
            "example",
            false,
            files,
        )
    };
    let mut snapshot = service.store.load().unwrap();
    snapshot.runtimes[0].ownership = Ownership::DetectedUnmanaged;
    snapshot.runtimes[0].availability = Availability::DetectedUnmanaged;
    service.store.save(&snapshot).unwrap();
    assert!(service.php_extension_runtime(id).is_err());
    assert!(plan(&files).is_err());
    snapshot.runtimes[0].ownership = Ownership::Managed;
    snapshot.runtimes[0].availability = Availability::Managed;
    service.store.save(&snapshot).unwrap();
    assert!(plan(&files).is_err());
    service
        .record_install_operation(Path::new(r"C:\php\php.exe"), "setup", "setup-key")
        .unwrap();
    assert!(plan(&Files {
        outside: true,
        ..Default::default()
    })
    .is_err());
    assert!(!plan(&files).unwrap().php_extension.unwrap().manual);
}

#[test]
fn extension_approval_and_apply_recheck_the_binding_and_snapshot() {
    let (service, request) = fixture();
    let mut files = Files::default();
    let plan = service
        .plan_php_extension(
            request.clone(),
            PhpExtensionAction::Uninstall,
            "example",
            true,
            &files,
        )
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    let mut tampered = plan.clone();
    tampered.php_extension.as_mut().unwrap().sha256 = "2".repeat(64);
    assert_eq!(
        service.apply_php_extension(&tampered, Some(&token), &files),
        Err(ApplicationError::PlanTampered)
    );
    tampered.php_extension = None;
    tampered.plan_hash = hash_plan(&tampered).unwrap();
    assert_eq!(
        service.issue_confirmation_token(&tampered),
        Err(ApplicationError::PlanTampered)
    );
    let mut mixed = plan.clone();
    mixed.backup_source = Some(BackupSourceBinding {
        path: r"C:\php\php.ini".into(),
        sha256: "2".repeat(64),
    });
    mixed.plan_hash = hash_plan(&mixed).unwrap();
    assert_eq!(
        service.issue_confirmation_token(&mixed),
        Err(ApplicationError::PlanTampered)
    );
    files.changed = true;
    assert_eq!(
        service.validate_php_extension_approval(&plan, &files),
        Err(ApplicationError::StateChanged)
    );
    assert_eq!(
        service.apply_php_extension(&plan, Some(&token), &files),
        Err(ApplicationError::StateChanged)
    );
    files.changed = false;
    php_sites::save(&service, request.runtime_id.as_ref().unwrap(), 8000);
    assert_eq!(
        service.apply_php_extension(&plan, Some(&token), &files),
        Err(ApplicationError::StateChanged)
    );
    assert!(service
        .plan_php_extension(
            request,
            PhpExtensionAction::Uninstall,
            "example",
            true,
            &files
        )
        .is_err());
    assert_eq!(files.writes.load(Ordering::Relaxed), 0);
}

#[test]
fn uncommitted_extension_effect_cannot_report_success() {
    let (service, request) = fixture();
    let files = Files {
        skip_commit: true,
        ..Default::default()
    };
    let plan = service
        .plan_php_extension(
            request,
            PhpExtensionAction::Upgrade,
            "example",
            true,
            &files,
        )
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    assert!(service
        .apply_php_extension(&plan, Some(&token), &files)
        .is_err());
    assert!(service.store.load().unwrap().operations.is_empty());
}

#[test]
fn extension_audit_failure_reaches_the_file_transaction() {
    struct FailedAudit(TestEnvironmentStore);
    impl EnvironmentStore for FailedAudit {
        fn load(&self) -> Result<EnvironmentSnapshot, PortError> {
            self.0.load()
        }
        fn save(&self, _: &EnvironmentSnapshot) -> Result<(), PortError> {
            Err(PortError::Platform("audit write failed".into()))
        }
    }
    let (service, request) = fixture();
    let service = Orchestrator::new(FailedAudit(service.store));
    let files = Files::default();
    let plan = service
        .plan_php_extension(
            request,
            PhpExtensionAction::Install,
            "example",
            true,
            &files,
        )
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    assert_eq!(
        service.apply_php_extension(&plan, Some(&token), &files),
        Err(PortError::Platform("audit write failed".into()).into())
    );
    assert_eq!(files.writes.load(Ordering::Relaxed), 1);
    assert!(service.store.load().unwrap().operations.is_empty());
}
