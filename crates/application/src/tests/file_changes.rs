use super::*;
use cxszn_menv_domain::ManualPhpRemoval;
use cxszn_menv_ports::PhpFileStore;
use std::sync::atomic::{AtomicBool, Ordering};

const OLD: &str = r"C:\Profile\cxszn-menv\versions\php\8.3.0\x86_64";
const NEW: &str = r"R:\MEnv\env\php\8.3.0";

#[derive(Default)]
struct Files {
    fail_cleanup: AtomicBool,
    applied: Mutex<Vec<String>>,
    processes: Mutex<Vec<cxszn_menv_domain::PhpProcess>>,
}

impl PhpFileStore for Files {
    fn inspect_manual(
        &self,
        executable: &Path,
        _: &str,
        removal: ManualPhpRemoval,
        backups: &[String],
    ) -> Result<PhpFileChange, PortError> {
        let mut change = self.inspect(executable, "", false, backups)?;
        change.manual_removal = Some(removal);
        if removal == ManualPhpRemoval::Unregister {
            change.processes = Some(vec![]);
        }
        Ok(change)
    }

    fn inspect(
        &self,
        executable: &Path,
        _: &str,
        migrate: bool,
        backups: &[String],
    ) -> Result<PhpFileChange, PortError> {
        let mut change =
            PhpFileChange::install(executable.parent().unwrap().to_string_lossy().into());
        change.source_identity = "fixture".into();
        if migrate {
            change.destination_directory = Some(NEW.into());
        } else {
            change.backup_paths = backups.to_owned();
            change.processes = Some(self.processes.lock().unwrap().clone());
        }
        Ok(change)
    }

    fn apply(
        &self,
        _: &PhpFileChange,
        plan: &str,
        commit: &mut dyn FnMut() -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        self.applied.lock().unwrap().push(plan.into());
        commit()
    }

    fn finish(&self, _: &PhpFileChange, _: &str) -> Result<(), PortError> {
        if self.fail_cleanup.load(Ordering::Relaxed) {
            return Err(PortError::Platform("busy".into()));
        }
        Ok(())
    }
}

#[test]
fn uninstall_binds_processes_and_never_applies_a_changed_pid_or_an_unapproved_plan() {
    let (service, id) = fixture();
    let files = Files::default();
    let worker = cxszn_menv_domain::PhpProcess {
        pid: 45,
        created_at: "134500000000000000".into(),
        executable: "php.exe".into(),
    };
    files.processes.lock().unwrap().push(worker.clone());
    let plan = service
        .plan_php_files(request(ChangeAction::Uninstall, &id), &files)
        .unwrap();
    assert_eq!(
        plan.php_files.as_ref().unwrap().processes.as_deref(),
        Some(std::slice::from_ref(&worker))
    );
    assert!(service.apply_php_files(&plan, None, &files).is_err());
    service.validate_php_file_approval(&plan, &files).unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    let mut forged = plan.clone();
    forged.php_files.as_mut().unwrap().processes = Some(vec![]);
    assert_eq!(
        service.apply_php_files(&forged, Some(&token), &files),
        Err(ApplicationError::PlanTampered)
    );
    files.processes.lock().unwrap()[0].created_at = "134600000000000000".into();
    assert_eq!(
        service.validate_php_file_approval(&plan, &files),
        Err(PortError::PhpProcessesChanged.into())
    );
    assert_eq!(
        service.apply_php_files(&plan, Some(&token), &files),
        Err(PortError::PhpProcessesChanged.into())
    );
    assert!(files.applied.lock().unwrap().is_empty());
    files.processes.lock().unwrap().clear();
    service
        .apply_php_files(&plan, Some(&token), &files)
        .unwrap();
    service
        .apply_php_files(&plan, Some(&token), &files)
        .unwrap();
    assert_eq!(files.applied.lock().unwrap().len(), 1);
}

fn request(action: ChangeAction, id: &RuntimeId) -> ChangeRequest {
    ChangeRequest {
        family: RuntimeFamily::Php,
        action,
        runtime_id: Some(id.clone()),
        target_runtime_id: None,
        idempotency_key: Uuid::new_v4().to_string(),
        actor: "desktop-ui".into(),
    }
}

fn fixture() -> (Orchestrator<TestEnvironmentStore, TestPathStore>, RuntimeId) {
    let mut snapshot = test_snapshot();
    let first = &mut snapshot.runtimes[0];
    first.executable_path = format!(r"{OLD}\php.exe");
    first.root_path = OLD.into();
    first.ini.path = Some(format!(r"{OLD}\php.ini").to_ascii_lowercase());
    first.id = RuntimeId::windows_php(&first.executable_path).unwrap();
    first.ownership = Ownership::Managed;
    first.availability = Availability::Managed;
    let id = first.id.clone();
    let mut other = first.clone();
    other.executable_path = r"R:\external\php.exe".into();
    other.id = RuntimeId::windows_php(&other.executable_path).unwrap();
    other.version = Some("8.5.11".into());
    other.ownership = Ownership::Manual;
    other.availability = Availability::Manual;
    snapshot.runtimes.push(other);
    let service = Orchestrator::with_path_store(
        TestEnvironmentStore {
            snapshot: Arc::new(Mutex::new(snapshot)),
        },
        TestPathStore {
            calls: Arc::default(),
        },
    );
    service
        .record_install_operation(Path::new(&format!(r"{OLD}\php.exe")), "install", "initial")
        .unwrap();
    (service, id)
}

#[test]
fn disable_and_uninstall_preserve_only_already_published_commands() {
    for uninstall in [false, true] {
        for (has_version_commands, unavailable) in [(true, false), (true, true), (false, false)] {
            let (service, keep) = fixture();
            let files = Files::default();
            let mut state = service.store.load().unwrap();
            let remove = state.runtimes[1].id.clone();
            for runtime in &mut state.runtimes {
                runtime.activation = Activation::Active;
            }
            if unavailable {
                state.runtimes[0].version = None;
                state.runtimes[0].availability = Availability::InvalidPath;
            }
            state.path_lease.enabled = true;
            let (default_id, expected) = if has_version_commands {
                let expected =
                    BTreeMap::from([("php".into(), keep.clone()), ("php83".into(), keep.clone())]);
                state.path_lease.php_commands.clone_from(&expected);
                state
                    .path_lease
                    .php_commands
                    .insert("php85".into(), remove.clone());
                state.path_lease.runtime_id = Some(keep.clone());
                (Some(keep.clone()), expected)
            } else {
                state.path_lease.runtime_id = Some(remove.clone());
                (None, BTreeMap::new())
            };
            service.store.save(&state).unwrap();
            let plan = if uninstall {
                service.plan_manual_php_removal(
                    request(ChangeAction::Uninstall, &remove),
                    ManualPhpRemoval::Unregister,
                    &files,
                )
            } else {
                service.plan_change(request(ChangeAction::Disable, &remove))
            }
            .unwrap();
            let preview = plan.php_commands.as_ref().unwrap();
            assert_eq!(preview.bindings, expected);
            assert_eq!(preview.default_id, default_id);
            let token = service.issue_confirmation_token(&plan).unwrap();
            if uninstall {
                service
                    .apply_php_files(&plan, Some(&token), &files)
                    .unwrap();
            } else {
                service.apply_change(&plan, Some(&token)).unwrap();
            }
            let state = service.store.load().unwrap();
            assert_eq!(state.path_lease.php_commands, expected);
            assert_eq!(state.path_lease.runtime_id, default_id);
            assert_eq!(state.runtimes[0].activation, Activation::Active);
        }
    }
}

#[test]
fn migrating_active_php83_then_rescanning_keeps_manual_php85_as_default() {
    let (service, id) = fixture();
    let files = Files::default();
    let manual = service.store.load().unwrap().runtimes[1].id.clone();
    for runtime_id in [&manual, &id] {
        let plan = service
            .plan_change(request(ChangeAction::Enable, runtime_id))
            .unwrap();
        let token = service.issue_confirmation_token(&plan).unwrap();
        service.apply_change(&plan, Some(&token)).unwrap();
    }
    let plan = service
        .plan_php_files(request(ChangeAction::Migrate, &id), &files)
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    service
        .apply_php_files(&plan, Some(&token), &files)
        .unwrap();
    let mut discovered = service.store.load().unwrap().runtimes[0].clone();
    discovered.ownership = Ownership::DetectedUnmanaged;
    discovered.availability = Availability::DetectedUnmanaged;
    discovered.activation = Activation::Disabled;
    let snapshot = service
        .scan_with_provider(
            &FixturePhpProvider {
                records: vec![discovered],
            },
            ScanRequest::default(),
        )
        .unwrap();
    assert_eq!(snapshot.runtimes.len(), 2);
    assert!(snapshot
        .runtimes
        .iter()
        .all(|r| r.activation == Activation::Active && r.id != id));
    let managed = snapshot
        .runtimes
        .iter()
        .find(|r| r.ownership == Ownership::Managed)
        .unwrap();
    assert_eq!(snapshot.path_lease.php_commands["php83"], managed.id);
    assert_eq!(snapshot.path_lease.php_commands["php85"], manual);
    assert_eq!(snapshot.path_lease.php_commands["php"], manual);
    assert_eq!(snapshot.path_lease.runtime_id, Some(manual));
}

#[test]
fn migrate_keeps_default_alias_ini_and_backup_lineage_then_uninstall_clears_only_this_branch() {
    let (service, id) = fixture();
    let files = Files::default();
    let other = service.store.load().unwrap().runtimes[1].id.clone();
    php_sites::save(&service, &id, 8000);
    php_sites::save(&service, &id, 8001);
    let unrelated = php_sites::save(&service, &other, 8002);
    for selected in [&id, &other] {
        let plan = service
            .plan_change(request(ChangeAction::Enable, selected))
            .unwrap();
        let token = service.issue_confirmation_token(&plan).unwrap();
        service.apply_change(&plan, Some(&token)).unwrap();
    }
    let backup_id = Uuid::new_v4().to_string();
    let mut state = service.store.load().unwrap();
    update_snapshot_after_change(
        &mut state,
        &request(ChangeAction::BackupIni, &id),
        "backup".into(),
        EnvironmentChangeAction::BackupIni,
        backup_id.clone(),
        "now".into(),
        "bound".into(),
    )
    .unwrap();
    service.store.save(&state).unwrap();
    let migration = service
        .plan_php_files(request(ChangeAction::Migrate, &id), &files)
        .unwrap();
    assert_eq!(
        service.apply_php_files(&migration, None, &files),
        Err(ApplicationError::ConfirmationRequired)
    );
    let token = service.issue_confirmation_token(&migration).unwrap();
    let receipt = service
        .apply_php_files(&migration, Some(&token), &files)
        .unwrap();
    assert_eq!(
        service
            .apply_php_files(&migration, Some(&token), &files)
            .unwrap(),
        receipt
    );
    assert_eq!(files.applied.lock().unwrap().len(), 1);
    let migrated = service.store.load().unwrap();
    let moved_id = RuntimeId::windows_php(&format!(r"{NEW}\php.exe")).unwrap();
    assert_eq!(migrated.runtimes[0].id, moved_id);
    assert!(migrated.php_sites[..2]
        .iter()
        .all(|site| site.runtime_id == moved_id
            && site.executable_path == migrated.runtimes[0].executable_path
            && !site.binding_removed));
    assert_eq!(migrated.php_sites[2], unrelated);
    assert_eq!(
        migrated.runtimes[0].ini.path,
        Some(format!(r"{NEW}\php.ini"))
    );
    assert_eq!(migrated.runtimes[0].activation, Activation::Active);
    assert_eq!(migrated.path_lease.runtime_id.as_ref(), Some(&moved_id));
    assert_eq!(migrated.path_lease.php_commands["php83"], moved_id);
    assert_eq!(migrated.path_lease.php_commands["composer83"], moved_id);
    assert_eq!(migrated.path_lease.php_commands["composer"], moved_id);
    assert_eq!(migrated.path_lease.php_commands["php85"], other);
    let uninstall = service
        .plan_php_files(request(ChangeAction::Uninstall, &moved_id), &files)
        .unwrap();
    assert_eq!(
        uninstall.php_files.as_ref().unwrap().backup_paths,
        vec![backup_id]
    );
    let token = service.issue_confirmation_token(&uninstall).unwrap();
    service
        .apply_php_files(&uninstall, Some(&token), &files)
        .unwrap();
    let removed = service.store.load().unwrap();
    assert!(removed.php_sites[..2]
        .iter()
        .all(|site| site.runtime_id == moved_id && site.binding_removed));
    assert_eq!(removed.php_sites[2], unrelated);
    assert_eq!(removed.runtimes, vec![migrated.runtimes[1].clone()]);
    assert_eq!(removed.path_lease.runtime_id, None);
    assert_eq!(
        removed.path_lease.php_commands,
        BTreeMap::from([
            ("composer85".into(), other.clone()),
            ("php85".into(), other)
        ])
    );
}

#[test]
fn manual_removal_is_explicit_preserves_other_commands_and_binds_the_selected_scope() {
    for mode in [
        ManualPhpRemoval::Unregister,
        ManualPhpRemoval::DeleteDirectory,
    ] {
        let (service, managed) = fixture();
        let files = Files::default();
        let manual = service.store.load().unwrap().runtimes[1].id.clone();
        let saved = php_sites::save(&service, &manual, 8000);
        for selected in [&manual, &managed] {
            let plan = service
                .plan_change(request(ChangeAction::Enable, selected))
                .unwrap();
            let token = service.issue_confirmation_token(&plan).unwrap();
            service.apply_change(&plan, Some(&token)).unwrap();
        }
        let mut state = service.store.load().unwrap();
        let backup = Uuid::new_v4().to_string();
        update_snapshot_after_change(
            &mut state,
            &request(ChangeAction::SaveIni, &manual),
            "save".into(),
            EnvironmentChangeAction::SaveIni,
            backup.clone(),
            "now".into(),
            "bound".into(),
        )
        .unwrap();
        service.store.save(&state).unwrap();
        let plan = service
            .plan_manual_php_removal(request(ChangeAction::Uninstall, &manual), mode, &files)
            .unwrap();
        let effect = plan.php_files.as_ref().unwrap();
        assert_eq!(effect.manual_removal, Some(mode));
        assert_eq!(effect.backup_paths, [backup]);
        assert_eq!(plan.php_commands.as_ref().unwrap().default_id, None);
        assert_eq!(
            service.apply_php_files(&plan, None, &files),
            Err(ApplicationError::ConfirmationRequired)
        );
        let token = service.issue_confirmation_token(&plan).unwrap();
        let mut forged = plan.clone();
        forged.php_files.as_mut().unwrap().manual_removal = None;
        assert_eq!(
            service.apply_php_files(&forged, Some(&token), &files),
            Err(ApplicationError::PlanTampered)
        );
        assert!(files.applied.lock().unwrap().is_empty());
        let result = service
            .apply_php_files(&plan, Some(&token), &files)
            .unwrap();
        assert_eq!(
            service
                .apply_php_files(&plan, Some(&token), &files)
                .unwrap(),
            result
        );
        let state = service.store.load().unwrap();
        assert_eq!(state.runtimes.len(), 1);
        assert_eq!(state.php_sites[0].id, saved.id);
        assert!(state.php_sites[0].binding_removed);
        let mut rediscovered = test_snapshot().runtimes.remove(0);
        rediscovered.id = manual;
        rediscovered.executable_path = saved.executable_path;
        let scanned = service
            .scan_with_provider(
                &FixturePhpProvider {
                    records: vec![rediscovered],
                },
                ScanRequest::default(),
            )
            .unwrap();
        assert!(scanned.php_sites[0].binding_removed);
        assert_eq!(
            state.path_lease.php_commands,
            BTreeMap::from([
                ("composer83".into(), managed.clone()),
                ("php83".into(), managed)
            ])
        );
        assert_eq!(files.applied.lock().unwrap().len(), 1);
    }
}

#[test]
fn unregister_still_works_for_an_obsolete_manual_entry_at_a_drive_root() {
    let (service, _) = fixture();
    let files = Files::default();
    let mut state = service.store.load().unwrap();
    let runtime = &mut state.runtimes[1];
    runtime.executable_path = r"R:\php.exe".into();
    runtime.version = None;
    runtime.id = RuntimeId::windows_php(&runtime.executable_path).unwrap();
    let manual = runtime.id.clone();
    service.store.save(&state).unwrap();
    let plan = service
        .plan_manual_php_removal(
            request(ChangeAction::Uninstall, &manual),
            ManualPhpRemoval::Unregister,
            &files,
        )
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    assert!(service.apply_php_files(&plan, Some(&token), &files).is_ok());
}

#[test]
fn manual_import_cannot_convert_a_managed_install_into_a_deletable_external_record() {
    let (service, _) = fixture();
    let before = service.store.load().unwrap();
    let mut candidate = before.runtimes[0].clone();
    candidate.ownership = Ownership::DetectedUnmanaged;
    candidate.availability = Availability::DetectedUnmanaged;
    assert!(service
        .register_verified_runtime_with_operation(candidate.clone(), "manual", "register")
        .is_err());
    assert!(service.register_verified_runtime(candidate).is_err());
    assert_eq!(service.store.load().unwrap(), before);
}

#[test]
fn manual_cleanup_cannot_be_redirected_to_another_directory_on_retry() {
    let (service, _) = fixture();
    let files = Files::default();
    let manual = service.store.load().unwrap().runtimes[1].id.clone();
    let plan = service
        .plan_manual_php_removal(
            request(ChangeAction::Uninstall, &manual),
            ManualPhpRemoval::DeleteDirectory,
            &files,
        )
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    files.fail_cleanup.store(true, Ordering::Relaxed);
    let Err(ApplicationError::PhpCleanupRequired { operation_id, .. }) =
        service.apply_php_files(&plan, Some(&token), &files)
    else {
        panic!("expected pending cleanup")
    };
    files.fail_cleanup.store(false, Ordering::Relaxed);
    let mut state = service.store.load().unwrap();
    state
        .operations
        .last_mut()
        .unwrap()
        .php_cleanup
        .as_mut()
        .unwrap()
        .install_directory = r"R:\other\php8.5.11".into();
    service.store.save(&state).unwrap();
    assert!(service.retry_php_cleanup(&operation_id, &files).is_err());
}

#[test]
fn manual_deletion_rejects_shared_directories_and_unregistered_or_managed_sources() {
    let (service, managed) = fixture();
    let files = Files::default();
    let mut snapshot = service.store.load().unwrap();
    let manual = snapshot.runtimes[1].id.clone();
    let plan = |id, mode| {
        service.plan_manual_php_removal(request(ChangeAction::Uninstall, id), mode, &files)
    };
    assert!(plan(&managed, ManualPhpRemoval::DeleteDirectory).is_err());
    snapshot.runtimes[0].executable_path = r"R:\external\project\php.exe".into();
    service.store.save(&snapshot).unwrap();
    assert!(plan(&manual, ManualPhpRemoval::DeleteDirectory).is_err());
    assert!(plan(&manual, ManualPhpRemoval::Unregister).is_ok());
    snapshot.runtimes[1].ownership = Ownership::DetectedUnmanaged;
    snapshot.runtimes[1].availability = Availability::DetectedUnmanaged;
    service.store.save(&snapshot).unwrap();
    assert!(plan(&manual, ManualPhpRemoval::Unregister).is_err());
    assert!(plan(&manual, ManualPhpRemoval::DeleteDirectory).is_err());
}

#[test]
fn rejects_manual_nested_unowned_and_tampered_file_plans() {
    let (service, id) = fixture();
    let files = Files::default();
    let mut state = service.store.load().unwrap();
    for action in [ChangeAction::Migrate, ChangeAction::Uninstall] {
        assert!(service
            .plan_php_files(request(action, &state.runtimes[1].id), &files)
            .is_err());
    }
    let mut plan = service
        .plan_php_files(request(ChangeAction::Uninstall, &id), &files)
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    plan.php_files.as_mut().unwrap().install_directory = r"R:\Other".into();
    assert_eq!(
        service.apply_php_files(&plan, Some(&token), &files),
        Err(ApplicationError::PlanTampered)
    );
    state.runtimes[1].executable_path = format!(r"{OLD}\external\php.exe");
    service.store.save(&state).unwrap();
    assert!(service
        .plan_php_files(request(ChangeAction::Uninstall, &id), &files)
        .is_err());
    state.runtimes.pop();
    state.operations.clear();
    service.store.save(&state).unwrap();
    assert!(service
        .plan_php_files(request(ChangeAction::Uninstall, &id), &files)
        .is_err());
    assert!(files.applied.lock().unwrap().is_empty());
}

#[test]
fn disabled_uninstall_keeps_path_untouched_and_retries_only_committed_cleanup() {
    let (service, id) = fixture();
    let files = Files::default();
    php_sites::save(&service, &id, 8000);
    files.fail_cleanup.store(true, Ordering::Relaxed);
    let plan = service
        .plan_php_files(request(ChangeAction::Uninstall, &id), &files)
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    let Err(ApplicationError::PhpCleanupRequired { operation_id, .. }) =
        service.apply_php_files(&plan, Some(&token), &files)
    else {
        panic!("missing pending cleanup")
    };
    assert!(service.cancel_operation(&operation_id).is_err());
    assert!(service.path_store.calls().is_empty());
    assert_eq!(service.store.load().unwrap().runtimes.len(), 1);
    assert!(service.store.load().unwrap().php_sites[0].binding_removed);
    files.fail_cleanup.store(false, Ordering::Relaxed);
    let receipt = service.retry_php_cleanup(&operation_id, &files).unwrap();
    assert_eq!(receipt.status, OperationStatus::Succeeded);
    assert_eq!(
        service.retry_php_cleanup(&operation_id, &files).unwrap(),
        receipt
    );
    assert_eq!(files.applied.lock().unwrap().len(), 1);
    assert!(service
        .get_operation_status(&operation_id)
        .unwrap()
        .php_cleanup
        .is_none());
}
