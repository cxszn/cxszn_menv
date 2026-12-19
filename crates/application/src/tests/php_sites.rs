use super::*;
use cxszn_menv_domain::{PhpSite, PhpSiteProject};

fn request(action: ChangeAction, runtime: &RuntimeId) -> ChangeRequest {
    ChangeRequest {
        action,
        family: RuntimeFamily::Php,
        runtime_id: Some(runtime.clone()),
        target_runtime_id: None,
        actor: "desktop-ui".into(),
        idempotency_key: Uuid::new_v4().to_string(),
    }
}

fn draft(runtime: &RuntimeId, port: u16) -> PhpSiteDraft {
    PhpSiteDraft {
        id: None,
        runtime_id: runtime.clone(),
        name: "  测试站点  ".into(),
        docroot: format!(r"D:\Web\site{port}"),
        project: None,
        port,
        allow_duplicate: false,
    }
}

fn plan<P: UserPathStore>(
    service: &Orchestrator<TestEnvironmentStore, P>,
    draft: PhpSiteDraft,
) -> Result<ChangePlan, ApplicationError> {
    let id = draft.id.clone();
    service.plan_php_site(
        request(ChangeAction::SaveSite, &draft.runtime_id),
        Some(draft),
        id.as_deref(),
        None,
    )
}

pub(super) fn save<P: UserPathStore>(
    service: &Orchestrator<TestEnvironmentStore, P>,
    runtime: &RuntimeId,
    port: u16,
) -> PhpSite {
    let plan = plan(service, draft(runtime, port)).unwrap();
    let token = service.issue_confirmation_token(&plan).unwrap();
    service.apply_php_site(&plan, Some(&token)).unwrap();
    plan.php_site.unwrap().site
}

fn fixture() -> (Orchestrator<TestEnvironmentStore>, RuntimeId) {
    let state = test_snapshot();
    let id = state.runtimes[0].id.clone();
    (
        Orchestrator::new(TestEnvironmentStore {
            snapshot: Arc::new(Mutex::new(state)),
        }),
        id,
    )
}

#[test]
fn only_a_successful_scan_dates_the_legacy_snapshot() {
    let legacy = br#"{"schemaVersion":"1","runtimes":[],"pathLease":{"scope":"user","enabled":false,"path":null,"runtimeId":null,"entries":[],"hash":"","updatedAt":null},"operations":[],"updatedAt":"1970-01-01T00:00:00.000Z"}"#;
    let service = Orchestrator::new(TestEnvironmentStore {
        snapshot: Arc::new(Mutex::new(serde_json::from_slice(legacy).unwrap())),
    });
    assert_eq!(
        hash_snapshot(&service.store.load().unwrap()).unwrap(),
        hash_bytes(legacy)
    );
    let scanned = service
        .scan_with_provider(&RescanningProvider, ScanRequest::default())
        .unwrap();
    let json = serde_json::to_value(&scanned).unwrap();
    assert_eq!(json["lastScanAt"], scanned.updated_at);
    service.store.snapshot.lock().unwrap().last_scan_at = Some("123Z".into());
    save(&service, &scanned.runtimes[0].id, 8000);
    assert_eq!(
        service.store.load().unwrap().last_scan_at.as_deref(),
        Some("123Z")
    );
}

#[test]
fn save_and_edit_use_the_selected_disabled_php_and_only_the_approved_plan() {
    let (service, runtime) = fixture();
    let first = plan(&service, draft(&runtime, 1024)).unwrap();
    let site = &first.php_site.as_ref().unwrap().site;
    assert_eq!(site.name, "测试站点");
    assert_eq!(site.version, "8.3.0");
    assert_eq!(site.executable_path, r"C:\php\php.exe");
    assert!(!site.binding_removed);
    assert_eq!(
        service.plan_change(first.request.clone()),
        Err(ApplicationError::UnsupportedChangeAction)
    );
    assert_eq!(
        service.apply_php_site(&first, None),
        Err(ApplicationError::ConfirmationRequired)
    );
    service.validate_php_site_approval(&first).unwrap();
    let token = service.issue_confirmation_token(&first).unwrap();
    assert_eq!(
        service.apply_change(&first, Some(&token)),
        Err(ApplicationError::UnsupportedChangeAction)
    );
    let mut forged = first.clone();
    forged.php_site = None;
    forged.plan_hash = hash_plan(&forged).unwrap();
    assert_eq!(
        service.issue_confirmation_token(&forged),
        Err(ApplicationError::PlanTampered)
    );
    let mut forged = first.clone();
    forged.php_site.as_mut().unwrap().server_id = Some("wrong-instance".into());
    assert_eq!(
        service.validate_change(&forged, Some(&token)),
        Err(ApplicationError::PlanTampered)
    );
    let mut forged = first.clone();
    forged.php_site.as_mut().unwrap().site.executable_path = r"C:\another\php.exe".into();
    forged.plan_hash = hash_plan(&forged).unwrap();
    assert!(service.validate_php_site_approval(&forged).is_err());
    let result = service.apply_php_site(&first, Some(&token)).unwrap();
    assert_eq!(
        service.apply_php_site(&first, Some(&token)).unwrap(),
        result
    );
    assert_eq!(
        service.apply_php_site(&first, None),
        Err(ApplicationError::ConfirmationRequired)
    );
    let state = service.store.load().unwrap();
    assert_eq!(state.operations.len(), 1);
    assert_eq!(
        state.operations[0].action,
        EnvironmentChangeAction::SaveSite
    );
    assert_eq!(state.runtimes, test_snapshot().runtimes);
    assert!(state.last_scan_at.is_none());
    let mut edit = draft(&runtime, u16::MAX);
    edit.id = Some(site.id.clone());
    let conflict = service
        .plan_php_site(
            first.request.clone(),
            Some(edit.clone()),
            Some(&site.id),
            None,
        )
        .unwrap();
    let conflict_token = service.issue_confirmation_token(&conflict).unwrap();
    assert_eq!(
        service.apply_php_site(&conflict, Some(&conflict_token)),
        Err(ApplicationError::IdempotencyConflict)
    );
    let update = plan(&service, edit).unwrap();
    let token = service.issue_confirmation_token(&update).unwrap();
    service.apply_php_site(&update, Some(&token)).unwrap();
    let state = service.store.load().unwrap();
    assert_eq!(state.php_sites.len(), 1);
    assert_eq!(state.php_sites[0].id, site.id);
    assert_eq!(state.php_sites[0].created_at, site.created_at);
    assert_eq!(state.php_sites[0].port, u16::MAX);
    assert_eq!(
        serde_json::from_slice::<EnvironmentSnapshot>(&serde_json::to_vec(&state).unwrap())
            .unwrap(),
        state
    );
}

#[test]
fn saved_sites_reject_browser_blocked_ports_but_allow_their_neighbours() {
    let (service, runtime) = fixture();
    for port in [
        1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667, 6668,
        6669, 6679, 6697, 10080,
    ] {
        assert!(plan(&service, draft(&runtime, port)).is_err(), "{port}");
    }
    for port in [1024, 5999, 6001, 6664, 6670, 8000, u16::MAX] {
        assert!(plan(&service, draft(&runtime, port)).is_ok(), "{port}");
    }
}

#[test]
fn project_settings_are_bound_to_the_approved_save_and_replay() {
    let (service, runtime) = fixture();
    let mut form = serde_json::to_value(draft(&runtime, 8000)).unwrap();
    assert!(form.get("project").is_none());
    form["docroot"] = r"D:\Web\site8000\public".into();
    form["project"] = serde_json::json!({
        "projectRoot": r"D:\Web\site8000", "runDirectory": "public", "framework": "laravel",
        "serverMode": "auto", "iniMode": "custom", "iniPath": r"C:\Config\my.ini"
    });
    let save = plan(&service, serde_json::from_value(form.clone()).unwrap()).unwrap();
    let token = service.issue_confirmation_token(&save).unwrap();
    let mut altered = serde_json::to_value(&save).unwrap();
    altered["phpSite"]["site"]["project"]["iniPath"] = r"C:\Config\other.ini".into();
    let altered = serde_json::from_value(altered).unwrap();
    assert_eq!(
        service.apply_php_site(&altered, Some(&token)),
        Err(ApplicationError::PlanTampered)
    );
    let receipt = service.apply_php_site(&save, Some(&token)).unwrap();
    assert_eq!(
        service.apply_php_site(&save, Some(&token)).unwrap(),
        receipt
    );
    let snapshot = service.store.load().unwrap();
    assert_eq!(snapshot.runtimes, test_snapshot().runtimes);
    assert_eq!(snapshot.operations.len(), 1);
    let stored = serde_json::to_value(&snapshot.php_sites[0]).unwrap();
    assert_eq!(stored["project"], form["project"]);
    form["project"]["command"] = "unexpected".into();
    assert!(serde_json::from_value::<PhpSiteDraft>(form).is_err());
}

#[test]
fn project_edits_require_matching_local_paths_and_explicit_configuration() {
    let (service, runtime) = fixture();
    let original = save(&service, &runtime, 8000);
    let legacy = serde_json::to_value(&original).unwrap();
    assert!(legacy.get("project").is_none());
    assert_eq!(serde_json::from_value::<PhpSite>(legacy).unwrap(), original);
    let mut edit = draft(&runtime, original.port);
    edit.id = Some(original.id);
    let mut project = PhpSiteProject {
        project_root: original.docroot,
        run_directory: ".".into(),
        framework: "php".into(),
        server_mode: "php".into(),
        ini_mode: "minimal".into(),
        ini_path: None,
    };
    let check = |project: &PhpSiteProject| {
        let mut value = edit.clone();
        value.project = Some(project.clone());
        plan(&service, value)
    };
    assert!(check(&project).is_ok());
    project.ini_mode = "version".into();
    assert!(check(&project).is_ok());
    for (field, value) in [
        ("projectRoot", "relative"),
        ("projectRoot", r"D:\other"),
        ("runDirectory", "elsewhere"),
        ("framework", "other"),
        ("serverMode", "shell"),
        ("iniMode", "default"),
        ("iniMode", "custom"),
        ("iniPath", r"C:\Config\other.ini"),
    ] {
        let mut bad = serde_json::to_value(&project).unwrap();
        bad[field] = value.into();
        assert!(
            check(&serde_json::from_value(bad).unwrap()).is_err(),
            "{field}={value}"
        );
    }
    project.ini_mode = "custom".into();
    for path in [
        "php.ini",
        r"\\host\share\php.ini",
        r"D:\..\php.ini",
        r"D:\php.txt",
    ] {
        project.ini_path = Some(path.into());
        assert!(check(&project).is_err(), "{path}");
    }
    project.ini_path = Some(r"C:\Config\dev.INI".into());
    for run in [
        "",
        "..",
        "../tmp",
        "web/../site",
        "web//site",
        r"web\site",
        "X:/web",
        "/web",
    ] {
        project.run_directory = run.into();
        edit.docroot = format!("{}/{run}", project.project_root);
        edit.project = Some(project.clone());
        assert!(plan(&service, edit.clone()).is_err(), "{run}");
    }
    project.run_directory = "web/入口".into();
    edit.docroot = r"d:\web\site8000\web\入口".into();
    edit.project = Some(project);
    let update = plan(&service, edit.clone()).unwrap();
    let token = service.issue_confirmation_token(&update).unwrap();
    service.apply_php_site(&update, Some(&token)).unwrap();
    assert_eq!(
        service.store.load().unwrap().php_sites[0].project,
        edit.project
    );
}

#[test]
fn save_checks_name_port_duplicate_root_runtime_and_snapshot() {
    let (service, runtime) = fixture();
    for name in [" ".to_string(), "a\nb".into(), "长".repeat(81)] {
        let mut value = draft(&runtime, 8000);
        value.name = name;
        assert!(plan(&service, value).is_err());
    }
    assert!(plan(&service, draft(&runtime, 1023)).is_err());
    let stale = plan(&service, draft(&runtime, 8001)).unwrap();
    let token = service.issue_confirmation_token(&stale).unwrap();
    let original = save(&service, &runtime, 8000);
    assert_eq!(
        service.apply_php_site(&stale, Some(&token)),
        Err(ApplicationError::StateChanged)
    );
    let mut other = draft(&runtime, 8001);
    other.docroot = "d:/web/SITE8000/".into();
    assert!(
        matches!(plan(&service, other.clone()), Err(ApplicationError::PhpSiteAlreadySaved { site_id, .. }) if site_id == original.id)
    );
    other.allow_duplicate = true;
    let second = plan(&service, other.clone()).unwrap();
    let token = service.issue_confirmation_token(&second).unwrap();
    service.apply_php_site(&second, Some(&token)).unwrap();
    let mut edit = draft(&runtime, 8000);
    edit.id = Some(original.id.clone());
    edit.name = "新名称".into();
    assert!(plan(&service, edit).is_ok());
    other.port = 8000;
    assert_eq!(
        plan(&service, other),
        Err(PortError::PhpServerPortInUse(8000).into())
    );
    let mut state = service.store.load().unwrap();
    state.runtimes[0].health = Health::Error;
    service.store.save(&state).unwrap();
    assert!(plan(&service, draft(&runtime, 8002)).is_err());
}

#[test]
fn duplicate_targets_use_the_executable_even_after_the_runtime_id_changes() {
    let (service, runtime) = fixture();
    save(&service, &runtime, 8000);
    let mut state = service.store.load().unwrap();
    let alternate = RuntimeId::windows_php(r"C:\php\php.exe").unwrap();
    state.runtimes[0].id = alternate.clone();
    service.store.save(&state).unwrap();
    let mut next = draft(&alternate, 8001);
    next.docroot = r"D:\Web\site8000".into();
    assert!(matches!(
        plan(&service, next.clone()),
        Err(ApplicationError::PhpSiteAlreadySaved { .. })
    ));
    state.runtimes[0].executable_path = r"D:\other\php.exe".into();
    service.store.save(&state).unwrap();
    assert!(plan(&service, next).is_ok());
}

#[test]
fn removing_an_orphan_checks_the_exact_saved_site_and_replays_without_php() {
    let (service, runtime) = fixture();
    let site = save(&service, &runtime, 8000);
    let mut orphaned = service.store.load().unwrap();
    orphaned.runtimes.clear();
    orphaned.php_sites[0].port = 6000;
    service.store.save(&orphaned).unwrap();
    let remove = service
        .plan_php_site(
            request(ChangeAction::RemoveSite, &runtime),
            None,
            Some(&site.id),
            Some("running"),
        )
        .unwrap();
    assert_eq!(
        service.plan_change(remove.request.clone()),
        Err(ApplicationError::UnsupportedChangeAction)
    );
    service.validate_php_site_approval(&remove).unwrap();
    let mut forged = remove.clone();
    forged.php_site.as_mut().unwrap().site.name.clear();
    forged.plan_hash = hash_plan(&forged).unwrap();
    assert!(service.validate_php_site_approval(&forged).is_err());
    let token = service.issue_confirmation_token(&remove).unwrap();
    assert_eq!(
        service.validate_change(&remove, Some(&token)).unwrap(),
        None
    );
    let receipt = service.apply_php_site(&remove, Some(&token)).unwrap();
    assert_eq!(
        service.validate_change(&remove, Some(&token)).unwrap(),
        Some(receipt)
    );
    let state = service.store.load().unwrap();
    assert!(state.php_sites.is_empty());
    assert_eq!(
        state.operations.last().unwrap().action,
        EnvironmentChangeAction::RemoveSite
    );
}
