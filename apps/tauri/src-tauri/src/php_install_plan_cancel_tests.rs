use super::*;
use cxszn_menv_core::application::Orchestrator;
use cxszn_menv_core::ports::EmptyEnvironmentStore;
use cxszn_menv_core::windows::SqliteEnvironmentStore;

fn fixture() -> (
    SqliteEnvironmentStore,
    PhpInstallPlanRecord,
    InstallPlanCatalog,
) {
    let root = std::env::temp_dir().join(format!("menv-install-cancel-{}", Uuid::new_v4()));
    let store = SqliteEnvironmentStore::new(root.join("state.sqlite3"), None);
    let location = InstallPlanCatalog {
        catalog: cxszn_menv_core::windows::embedded_php_catalog().unwrap(),
        data_root: root.join("user-data"),
        client_root: root.join("client"),
    };
    let spec = location.spec("php-8.5.11-nts-x64").unwrap();
    let mut plan = ChangePlan {
        plan_id: Uuid::new_v4().to_string(),
        plan_hash: String::new(),
        request: ChangeRequest {
            action: ChangeAction::Install,
            family: cxszn_menv_core::domain::RuntimeFamily::Php,
            runtime_id: None,
            target_runtime_id: None,
            idempotency_key: Uuid::new_v4().to_string(),
            actor: "test".to_owned(),
        },
        requires_confirmation: true,
        created_at_epoch_seconds: now_epoch_seconds(),
        expires_at_epoch_seconds: now_epoch_seconds() + 300,
        snapshot_hash: snapshot_hash(&EnvironmentSnapshot::default()).unwrap(),
        backup_source: None,
        ini_save: None,
        php_commands: None,
        php_upgrade: None,
        php_extension: None,
        php_site: None,
        php_files: Some(cxszn_menv_core::application::PhpFileChange::install(
            spec.managed_directory.to_string_lossy().into_owned(),
        )),
    };
    plan.plan_hash = install_plan_hash(&plan, &spec).unwrap();
    (
        store,
        PhpInstallPlanRecord {
            plan,
            spec,
            result: None,
            status: PhpInstallPlanStatus::Pending,
        },
        location,
    )
}

#[test]
fn pending_install_cancellation_is_durable_idempotent_and_cannot_be_reapplied() {
    let (store, record, location) = fixture();
    let stale = HashMap::from([(record.plan.plan_id.clone(), record.clone())]);
    persist_php_install_plans_in_store(&store, &stale).unwrap();
    cancel_php_install_plan_in_store(&store, &record.plan.plan_id).unwrap();
    cancel_php_install_plan_in_store(&store, &record.plan.plan_id).unwrap();
    let loaded = read_php_install_plans_from_store(&store).unwrap();
    assert_eq!(
        loaded[&record.plan.plan_id].status,
        PhpInstallPlanStatus::Cancelled
    );
    let artifacts = cxszn_menv_core::windows::list_php_artifacts(
        &cxszn_menv_core::windows::embedded_php_catalog().unwrap(),
    )
    .unwrap();
    assert!(
        summarize_php_install_plans(&loaded, &artifacts, now_epoch_seconds(), &location).is_empty()
    );
    assert_eq!(
        error_payload(
            &reusable_php_install_plan(
                &loaded,
                &record.plan.request.idempotency_key,
                &record.plan.request.actor,
                &record.spec
            )
            .unwrap_err()
        )
        .code,
        "PLAN_CANCELLED",
    );
    let service = Orchestrator::new(EmptyEnvironmentStore);
    let token = service.issue_confirmation_token(&record.plan).unwrap();
    // The caller still holds its pre-cancellation record, as a second process would.
    let error = prepare_php_install_apply_in_store(
        &store,
        &stale[&record.plan.plan_id].plan,
        Some(&token),
        &service,
        &location,
    )
    .unwrap_err();
    assert_eq!(error_payload(&error).code, "PLAN_CANCELLED");
    assert!(!record.spec.staging_root.exists());
    assert!(!record.spec.managed_directory.exists());
}

#[test]
fn started_and_completed_install_plans_cannot_be_cancelled() {
    let (store, mut record, location) = fixture();
    let service = Orchestrator::new(EmptyEnvironmentStore);
    let token = service.issue_confirmation_token(&record.plan).unwrap();
    persist_php_install_plans_in_store(
        &store,
        &HashMap::from([(record.plan.plan_id.clone(), record.clone())]),
    )
    .unwrap();
    prepare_php_install_apply_in_store(&store, &record.plan, Some(&token), &service, &location)
        .unwrap();
    assert_eq!(
        cancel_php_install_plan_in_store(&store, &record.plan.plan_id).unwrap_err(),
        ApplicationError::OperationNotCancellable
    );
    record.result = Some(EnvironmentSnapshot::default());
    persist_php_install_plans_in_store(
        &store,
        &HashMap::from([(record.plan.plan_id.clone(), record.clone())]),
    )
    .unwrap();
    assert_eq!(
        cancel_php_install_plan_in_store(&store, &record.plan.plan_id).unwrap_err(),
        ApplicationError::OperationNotCancellable
    );
}

#[test]
fn expired_confirmation_is_rechecked_before_install_is_marked_started() {
    let (store, mut record, location) = fixture();
    let service = Orchestrator::new(EmptyEnvironmentStore);
    record.plan.expires_at_epoch_seconds = now_epoch_seconds().saturating_sub(1);
    record.plan.plan_hash = install_plan_hash(&record.plan, &record.spec).unwrap();
    persist_php_install_plans_in_store(
        &store,
        &HashMap::from([(record.plan.plan_id.clone(), record.clone())]),
    )
    .unwrap();
    let token = ConfirmationToken {
        value: "expired".to_owned(),
        plan_id: record.plan.plan_id.clone(),
        plan_hash: record.plan.plan_hash.clone(),
        actor: record.plan.request.actor.clone(),
        expires_at_epoch_seconds: record.plan.expires_at_epoch_seconds,
    };
    assert_eq!(
        prepare_php_install_apply_in_store(&store, &record.plan, Some(&token), &service, &location)
            .unwrap_err(),
        ApplicationError::PlanExpired
    );
    assert_eq!(
        read_php_install_plans_from_store(&store).unwrap()[&record.plan.plan_id].status,
        PhpInstallPlanStatus::Pending
    );
}

#[test]
fn install_cancellation_envelopes_match_the_contract_fixture() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../crates/application/schema/fixtures/native-install-plan-cancel.cases.json"
    ))
    .unwrap();
    let (store, record, _location) = fixture();
    let missing = cancel_php_install_plan_in_store(&store, &record.plan.plan_id).unwrap_err();
    let missing = serde_json::to_value(Envelope::<()>::failure(missing)).unwrap();
    assert_eq!(missing["error"]["code"], cases["missingCode"]);
    assert_eq!(missing["ok"], false);
    assert!(!missing["request_id"].as_str().unwrap().is_empty());
    let success = serde_json::to_value(Envelope::success(())).unwrap();
    for key in ["schema_version", "ok", "result"] {
        assert_eq!(success[key], cases["success"][key]);
    }
    assert_eq!(
        serde_json::to_value([
            PhpInstallPlanStatus::Pending,
            PhpInstallPlanStatus::Started,
            PhpInstallPlanStatus::Cancelled
        ])
        .unwrap(),
        cases["statuses"]
    );
    assert_eq!(
        error_payload(&ApplicationError::OperationNotCancellable).code,
        cases["startedOrCompletedCode"]
    );
}

#[test]
fn started_install_retry_preserves_existing_recovery_path() {
    let (store, record, location) = fixture();
    persist_php_install_plans_in_store(
        &store,
        &HashMap::from([(record.plan.plan_id.clone(), record.clone())]),
    )
    .unwrap();
    let service = Orchestrator::new(EmptyEnvironmentStore);
    let token = service.issue_confirmation_token(&record.plan).unwrap();
    let first =
        prepare_php_install_apply_in_store(&store, &record.plan, Some(&token), &service, &location)
            .unwrap();
    let replay =
        prepare_php_install_apply_in_store(&store, &record.plan, Some(&token), &service, &location)
            .unwrap();
    assert_eq!(first.status, PhpInstallPlanStatus::Started);
    assert_eq!(replay.status, PhpInstallPlanStatus::Started);
    assert_eq!(replay.spec.managed_directory, first.spec.managed_directory);
    assert!(replay.result.is_none());
}

#[test]
fn legacy_install_plan_payload_defaults_to_pending() {
    let (_store, record, _location) = fixture();
    let mut value = serde_json::to_value(record).unwrap();
    value.as_object_mut().unwrap().remove("status");
    let restored: PhpInstallPlanRecord = serde_json::from_value(value).unwrap();
    assert_eq!(restored.status, PhpInstallPlanStatus::Pending);
}

#[test]
fn legacy_pending_install_plan_is_not_reused() {
    let (store, record, location) = fixture();
    let mut old = record.clone();
    old.spec = cxszn_menv_core::windows::create_php_install_spec(
        &location.catalog,
        "php-8.5.11-nts-x64",
        &location.data_root,
    )
    .unwrap();
    old.plan.php_files = None;
    old.plan.plan_hash = install_plan_hash(&old.plan, &old.spec).unwrap();
    let plans = HashMap::from([(old.plan.plan_id.clone(), old.clone())]);
    persist_php_install_plans_in_store(&store, &plans).unwrap();
    assert_eq!(
        reusable_php_install_plan(
            &plans,
            &old.plan.request.idempotency_key,
            &old.plan.request.actor,
            &record.spec
        )
        .unwrap_err(),
        ApplicationError::IdempotencyConflict,
    );
    let artifacts = cxszn_menv_core::windows::list_php_artifacts(&location.catalog).unwrap();
    assert!(
        summarize_php_install_plans(&plans, &artifacts, now_epoch_seconds(), &location).is_empty()
    );
    let service = Orchestrator::new(EmptyEnvironmentStore);
    let token = service.issue_confirmation_token(&old.plan).unwrap();
    assert_eq!(
        prepare_php_install_apply_in_store(&store, &old.plan, Some(&token), &service, &location)
            .unwrap_err(),
        ApplicationError::PlanTampered
    );
}

#[test]
fn completed_install_replay_uses_current_snapshot_and_rejects_a_removed_runtime() {
    use cxszn_menv_core::domain::{
        Architecture, RuntimeFamily, RuntimeId, RuntimeRecord, RuntimeSource,
    };
    use cxszn_menv_core::ports::EnvironmentStore;

    let (store, mut record, location) = fixture();
    let path = record.spec.managed_directory.join(&record.spec.entrypoint);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"registered fixture").unwrap();
    let executable = path.to_string_lossy();
    let runtime = RuntimeRecord::discovered(
        RuntimeId::windows_php(&executable).unwrap(),
        RuntimeFamily::Php,
        "8.5.11",
        Architecture::X64,
        executable,
        RuntimeSource::ManagedCatalog,
    );
    store
        .save(&EnvironmentSnapshot {
            runtimes: vec![runtime],
            ..EnvironmentSnapshot::default()
        })
        .unwrap();
    let service = Orchestrator::new(store.clone());
    record.status = PhpInstallPlanStatus::Started;
    let installed = service
        .record_install_operation(
            &path,
            &record.plan.plan_id,
            &record.plan.request.idempotency_key,
        )
        .unwrap();
    record.result = Some(installed.clone());
    let token = service.issue_confirmation_token(&record.plan).unwrap();
    persist_php_install_plans_in_store(
        &store,
        &HashMap::from([(record.plan.plan_id.clone(), record.clone())]),
    )
    .unwrap();
    let mut current = installed;
    current.updated_at = "current fixture".to_owned();
    store.save(&current).unwrap();
    let replay =
        prepare_php_install_apply_in_store(&store, &record.plan, Some(&token), &service, &location)
            .unwrap();
    assert_eq!(replay.result, Some(current.clone()));

    current.runtimes.clear();
    store.save(&current).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(
        prepare_php_install_apply_in_store(&store, &record.plan, Some(&token), &service, &location)
            .unwrap_err(),
        ApplicationError::StateChanged
    );
    std::fs::remove_dir_all(location.client_root.parent().unwrap()).unwrap();
}

#[test]
fn a_conflicting_directory_stays_external_and_does_not_start_the_install_plan() {
    let (store, record, location) = fixture();
    let service = Orchestrator::new(EmptyEnvironmentStore);
    let token = service.issue_confirmation_token(&record.plan).unwrap();
    let path = record.spec.managed_directory.join(&record.spec.entrypoint);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"unrelated PHP executable").unwrap();
    persist_php_install_plans_in_store(
        &store,
        &HashMap::from([(record.plan.plan_id.clone(), record.clone())]),
    )
    .unwrap();
    let error =
        prepare_php_install_apply_in_store(&store, &record.plan, Some(&token), &service, &location)
            .unwrap_err();
    let saved = read_php_install_plans_from_store(&store).unwrap();
    let bytes = std::fs::read(path).unwrap();
    std::fs::remove_dir_all(location.client_root.parent().unwrap()).unwrap();
    assert_eq!(error_payload(&error).code, "VERSION_EXISTS");
    assert_eq!(
        saved[&record.plan.plan_id].status,
        PhpInstallPlanStatus::Pending
    );
    assert_eq!(bytes, b"unrelated PHP executable");
}

#[test]
fn published_journal_is_bound_to_the_approved_plan_and_fixed_artifact() {
    let (_store, record, location) = fixture();
    let path = record.spec.managed_directory.join(&record.spec.entrypoint);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"published fixture").unwrap();
    cxszn_menv_core::windows::install::append_install_journal_for_plan(
        &record.spec,
        "published",
        None,
        Some(&record.plan.plan_id),
    )
    .unwrap();
    assert!(has_published_install(&record.spec, &record.plan.plan_id));
    assert!(!has_published_install(
        &record.spec,
        "another approved plan"
    ));
    let mut changed = record.spec.clone();
    changed.expected_sha256 = "a".repeat(64);
    assert!(!has_published_install(&changed, &record.plan.plan_id));
    std::fs::remove_dir_all(location.client_root.parent().unwrap()).unwrap();
}

#[test]
fn published_client_install_recovery_persists_the_original_operation_once() {
    use cxszn_menv_core::domain::{
        Architecture, EnvironmentChangeAction, OperationStatus, RuntimeFamily, RuntimeId,
        RuntimeRecord, RuntimeSource,
    };
    use cxszn_menv_core::ports::EnvironmentStore;
    use cxszn_menv_core::windows::{
        install::append_install_journal_for_plan, WindowsUserPathStore,
    };

    let (store, mut record, location) = fixture();
    let root = location.client_root.parent().unwrap();
    let target = record.spec.managed_directory.join(&record.spec.entrypoint);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(&target, b"already registered fixture").unwrap();
    let executable = target.to_string_lossy();
    let runtime = RuntimeRecord::discovered(
        RuntimeId::windows_php(&executable).unwrap(),
        RuntimeFamily::Php,
        "8.5.11",
        Architecture::X64,
        executable,
        RuntimeSource::ManagedCatalog,
    );
    store
        .save(&EnvironmentSnapshot {
            runtimes: vec![runtime.clone()],
            ..EnvironmentSnapshot::default()
        })
        .unwrap();
    record.status = PhpInstallPlanStatus::Started;
    persist_php_install_plans_in_store(
        &store,
        &HashMap::from([(record.plan.plan_id.clone(), record.clone())]),
    )
    .unwrap();
    append_install_journal_for_plan(&record.spec, "published", None, Some(&record.plan.plan_id))
        .unwrap();
    let service = Orchestrator::with_path_store(
        store.clone(),
        WindowsUserPathStore::new(root.join("bin")).unwrap(),
    );
    let journal_root = location.data_root.join("operations").join("php");
    let legacy_root = location.data_root.join("versions").join("php");
    recover_php_install_journals_at(
        &service,
        &journal_root,
        &legacy_root,
        Some((&location, &store)),
    )
    .unwrap();
    let recovered = service.get_environment_state().unwrap();
    assert_eq!(recovered.runtimes, vec![runtime]);
    assert_eq!(recovered.operations.len(), 1);
    assert_eq!(recovered.operations[0].plan_id, record.plan.plan_id);
    assert_eq!(
        recovered.operations[0].action,
        EnvironmentChangeAction::Install
    );
    assert_eq!(recovered.operations[0].status, OperationStatus::Succeeded);
    recover_php_install_journals_at(
        &service,
        &journal_root,
        &legacy_root,
        Some((&location, &store)),
    )
    .unwrap();
    assert_eq!(service.get_environment_state().unwrap(), recovered);
    std::fs::remove_dir_all(root).unwrap();
}
