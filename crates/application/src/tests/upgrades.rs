use super::*;
use cxszn_menv_domain::{PhpExtensionMigration, PhpExtensionMigrationAction, PhpUpgradeBinding};
use cxszn_menv_ports::PhpUpgradeStore;
use std::sync::atomic::{AtomicUsize, Ordering};

const SOURCE: &str = r"R:\MEnv\env\php\8.3.9\php.exe";
const TARGET: &str = r"R:\MEnv\env\php\8.3.15\php.exe";
const ARTIFACT: &str = "php-8.3.15-nts-x64";

#[derive(Default)]
struct UpgradeStore {
    calls: AtomicUsize,
    bad_module: bool,
    migrations: Vec<PhpExtensionMigration>,
}

impl PhpUpgradeStore for UpgradeStore {
    fn inspect(
        &self,
        source: &RuntimeRecord,
        artifact_id: Option<&str>,
        target: Option<&RuntimeRecord>,
    ) -> Result<PhpUpgradeBinding, PortError> {
        Ok(PhpUpgradeBinding {
            artifact_id: artifact_id.map(str::to_owned),
            source_version: source.version.clone().unwrap(),
            target_version: target
                .and_then(|r| r.version.clone())
                .unwrap_or_else(|| "8.3.15".into()),
            target_executable: target
                .map(|r| r.executable_path.clone())
                .unwrap_or_else(|| TARGET.into()),
            target_exists: target.is_some(),
            config_source: None,
            config_identity: "bound".into(),
            extensions: vec!["curl".into()],
            external_extensions: vec![],
            extension_migrations: self.migrations.clone(),
        })
    }

    fn apply(
        &self,
        source: &RuntimeRecord,
        target: Option<&RuntimeRecord>,
        binding: &PhpUpgradeBinding,
        _: &str,
        commit: &mut dyn FnMut(RuntimeRecord) -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.bad_module {
            return Err(PortError::Platform("curl could not be loaded".into()));
        }
        let mut verified = target.unwrap_or(source).clone();
        verified.executable_path = binding.target_executable.clone();
        verified.version = Some(binding.target_version.clone());
        verified.id = RuntimeId::windows_php(&verified.executable_path).unwrap();
        verified.activation = Activation::Disabled;
        verified.health = Health::Healthy;
        commit(verified)
    }
}

type Service = Orchestrator<TestEnvironmentStore, TestPathStore>;

fn fixture() -> (Service, RuntimeId, RuntimeId) {
    let mut snapshot = test_snapshot();
    let php = &mut snapshot.runtimes[0];
    php.id = RuntimeId::windows_php(SOURCE).unwrap();
    php.version = Some("8.3.9".into());
    php.executable_path = SOURCE.into();
    php.ownership = Ownership::Managed;
    php.availability = Availability::Managed;
    php.health = Health::Healthy;
    let old = php.id.clone();
    let mut other = php.clone();
    other.id = RuntimeId::new("manual-85").unwrap();
    other.version = Some("8.5.11".into());
    other.ownership = Ownership::Manual;
    other.availability = Availability::Manual;
    other.executable_path = r"R:\manual\php.exe".into();
    let manual = other.id.clone();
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
        .record_install_operation(Path::new(SOURCE), "install", "install-source")
        .unwrap();
    (service, old, manual)
}

fn change(action: ChangeAction, source: &RuntimeId, target: Option<RuntimeId>) -> ChangeRequest {
    ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(source.clone()),
        target_runtime_id: target,
        idempotency_key: Uuid::new_v4().to_string(),
        actor: "desktop-ui".into(),
    }
}

fn enable(service: &Service, id: &RuntimeId) {
    let plan = service
        .plan_change(change(ChangeAction::Enable, id, None))
        .unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    service.apply_change(&plan, Some(&token)).unwrap();
}

fn upgrade(service: &Service, id: &RuntimeId, store: &UpgradeStore) -> ChangePlan {
    service
        .plan_php_upgrade(
            change(ChangeAction::Upgrade, id, None),
            Some(ARTIFACT),
            Some("8.3.15"),
            store,
        )
        .unwrap()
}

fn apply(service: &Service, plan: &ChangePlan, store: &UpgradeStore) -> OperationReceipt {
    service.validate_php_upgrade_approval(plan, store).unwrap();
    let token = service.issue_confirmation_token(plan).unwrap();
    let receipt = service
        .apply_php_upgrade(plan, Some(&token), store)
        .unwrap();
    assert_eq!(
        service
            .apply_php_upgrade(plan, Some(&token), store)
            .unwrap(),
        receipt
    );
    receipt
}

#[test]
fn patch_upgrade_and_offline_rollback_preserve_the_correct_default_and_replay_once() {
    for manual_default in [false, true] {
        let (service, old, other) = fixture();
        let store = UpgradeStore::default();
        for id in if manual_default {
            [&other, &old]
        } else {
            [&old, &other]
        } {
            enable(&service, id);
        }
        let plan = upgrade(&service, &old, &store);
        let next = RuntimeId::windows_php(TARGET).unwrap();
        let bindings = &plan.php_commands.as_ref().unwrap().bindings;
        assert_eq!(bindings["php83"], next);
        assert_eq!(bindings["composer83"], next);
        apply(&service, &plan, &store);
        let state = service.store.load().unwrap();
        assert_eq!(state.runtimes.len(), 3);
        assert_eq!(state.runtimes[0].activation, Activation::Disabled);
        assert_eq!(state.path_lease.php_commands["php85"], other);
        assert_eq!(state.path_lease.php_commands["composer85"], other);
        assert_eq!(
            state.path_lease.php_commands["php"],
            if manual_default {
                other.clone()
            } else {
                next.clone()
            }
        );
        assert_eq!(
            state.path_lease.php_commands["composer"],
            state.path_lease.php_commands["php"]
        );
        assert_eq!(
            state
                .operations
                .last()
                .unwrap()
                .previous_runtime_id
                .as_ref(),
            Some(&old)
        );
        let back = service
            .plan_php_upgrade(
                change(ChangeAction::Rollback, &next, Some(old.clone())),
                None,
                None,
                &store,
            )
            .unwrap();
        assert!(back.php_upgrade.as_ref().unwrap().artifact_id.is_none());
        apply(&service, &back, &store);
        let state = service.store.load().unwrap();
        assert_eq!(state.path_lease.php_commands["php83"], old);
        assert_eq!(state.path_lease.php_commands["composer83"], old);
        assert_eq!(
            state.path_lease.php_commands["php"],
            if manual_default { other } else { old.clone() }
        );
        assert_eq!(
            state.path_lease.php_commands["composer"],
            state.path_lease.php_commands["php"]
        );
        assert!(
            upgrade(&service, &old, &store)
                .php_upgrade
                .unwrap()
                .target_exists
        );
        assert_eq!(store.calls.load(Ordering::Relaxed), 2);
    }
}

#[test]
fn a_disabled_branch_upgrades_and_rolls_back_without_writing_path() {
    let (service, old, _) = fixture();
    let store = UpgradeStore::default();
    let saved = php_sites::save(&service, &old, 8000);
    let plan = upgrade(&service, &old, &store);
    assert!(plan.php_commands.is_none());
    apply(&service, &plan, &store);
    assert_eq!(service.store.load().unwrap().php_sites[0], saved);
    let next = RuntimeId::windows_php(TARGET).unwrap();
    let back = service
        .plan_php_upgrade(
            change(ChangeAction::Rollback, &next, Some(old)),
            None,
            None,
            &store,
        )
        .unwrap();
    apply(&service, &back, &store);
    assert_eq!(service.store.load().unwrap().php_sites[0], saved);
    assert!(service.path_store.calls().is_empty());
    assert!(service
        .store
        .load()
        .unwrap()
        .runtimes
        .iter()
        .all(|r| r.activation == Activation::Disabled));
}

#[test]
fn rejects_manual_cross_branch_tampered_and_unapproved_upgrades_before_effects() {
    let (service, old, other) = fixture();
    let store = UpgradeStore::default();
    for (id, version) in [
        (&old, "8.4.1"),
        (&old, "8.3.8"),
        (&old, "8.3.9"),
        (&other, "8.5.12"),
    ] {
        assert!(service
            .plan_php_upgrade(
                change(ChangeAction::Upgrade, id, None),
                Some(ARTIFACT),
                Some(version),
                &store
            )
            .is_err());
    }
    assert!(service
        .plan_php_upgrade(
            change(ChangeAction::Rollback, &old, Some(other)),
            None,
            None,
            &store
        )
        .is_err());
    let mut plan = upgrade(&service, &old, &store);
    assert_eq!(
        service.apply_php_upgrade(&plan, None, &store),
        Err(ApplicationError::ConfirmationRequired)
    );
    let token = service.issue_confirmation_token(&plan).unwrap();
    assert!(service.apply_change(&plan, Some(&token)).is_err());
    plan.php_upgrade.as_mut().unwrap().extensions.clear();
    assert_eq!(
        service.apply_php_upgrade(&plan, Some(&token), &store),
        Err(ApplicationError::PlanTampered)
    );
    assert_eq!(store.calls.load(Ordering::Relaxed), 0);
}

#[test]
fn blocked_extension_migration_is_visible_but_cannot_be_approved_or_applied() {
    let (service, old, _) = fixture();
    let earlier = upgrade(&service, &old, &UpgradeStore::default());
    let legacy = serde_json::to_value(&earlier).unwrap();
    assert!(legacy.get("phpExtension").is_none());
    assert!(legacy["phpUpgrade"].get("extensionMigrations").is_none());
    assert_eq!(
        serde_json::from_value::<ChangePlan>(legacy).unwrap(),
        earlier
    );
    let token = service.issue_confirmation_token(&earlier).unwrap();
    let store = UpgradeStore {
        migrations: vec![PhpExtensionMigration {
            dll_name: "php_test.dll".into(),
            artifact_id: None,
            enabled: true,
            action: PhpExtensionMigrationAction::Block,
            reason: "当前扩展没有匹配的目标版本".into(),
        }],
        ..Default::default()
    };
    let plan = upgrade(&service, &old, &store);
    assert_eq!(
        plan.php_upgrade.as_ref().unwrap().extension_migrations,
        store.migrations
    );
    let error = service
        .validate_php_upgrade_approval(&plan, &store)
        .unwrap_err();
    assert!(error.to_string().contains(&store.migrations[0].reason));
    assert_eq!(service.issue_confirmation_token(&plan), Err(error.clone()));
    assert_eq!(
        service.apply_php_upgrade(&earlier, Some(&token), &store),
        Err(error)
    );
    assert_eq!(store.calls.load(Ordering::Relaxed), 0);
}

#[test]
fn failed_extension_check_never_switches_the_original_php() {
    let (service, old, _) = fixture();
    enable(&service, &old);
    let store = UpgradeStore {
        bad_module: true,
        ..Default::default()
    };
    let before = service.store.load().unwrap();
    let plan = upgrade(&service, &old, &store);
    let token = service.issue_confirmation_token(&plan).unwrap();
    assert!(service
        .apply_php_upgrade(&plan, Some(&token), &store)
        .is_err());
    assert_eq!(service.store.load().unwrap(), before);
    assert_eq!(service.path_store.calls().len(), 1);
}
