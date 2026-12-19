use super::*;
use cxszn_menv_core::domain::{Architecture, RuntimeId, RuntimeRecord, RuntimeSource};
use cxszn_menv_core::windows::SqliteEnvironmentStore;
use std::fs;

#[test]
fn saved_sites_reload_without_autostart_and_keep_files_on_removal() {
    let root = std::env::temp_dir().join(format!("menv-sites-{}", Uuid::new_v4()));
    let data = root.join("data");
    let client = root.join("client");
    let public = root.join("demo").join("public");
    fs::create_dir_all(&public).unwrap();
    fs::write(public.join("index.php"), "keep").unwrap();
    let executable = client.join(r"env\php\8.5.11\php.exe");
    fs::create_dir_all(executable.parent().unwrap()).unwrap();
    fs::write(&executable, "not executed").unwrap();
    let path = executable.to_string_lossy().into_owned();
    let runtime = RuntimeRecord::discovered(
        RuntimeId::windows_php(&path).unwrap(),
        RuntimeFamily::Php,
        "8.5.11",
        Architecture::X64,
        path,
        RuntimeSource::ManagedCatalog,
    );
    let db = data.join("state.sqlite3");
    let store = SqliteEnvironmentStore::new(db.clone(), None);
    store
        .save(&EnvironmentSnapshot {
            runtimes: vec![runtime.clone()],
            ..Default::default()
        })
        .unwrap();
    let service = Orchestrator::new(store.clone()).with_confirmation_store(store.clone());
    let mut servers = LocalServers::default();
    let mut draft = PhpSiteDraft {
        project: None,
        id: None,
        runtime_id: runtime.id.clone(),
        name: "商城".into(),
        docroot: client.to_string_lossy().into_owned(),
        port: 8123,
        allow_duplicate: false,
    };
    let key = || Uuid::new_v4().to_string();
    assert!(plan_site(
        &service,
        &mut servers,
        Some(draft.clone()),
        None,
        key(),
        &data,
        &client
    )
    .is_err());
    draft.docroot = public.to_string_lossy().into_owned();
    let plan = plan_site(
        &service,
        &mut servers,
        Some(draft),
        None,
        key(),
        &data,
        &client,
    )
    .unwrap();
    let id = plan.php_site.as_ref().unwrap().site.id.clone();
    assert!(store.load().unwrap().php_sites.is_empty());
    let token = service.issue_confirmation_token(&plan).unwrap();
    let receipt = apply_site(&service, &mut servers, &plan, &token, &data, &client).unwrap();
    assert_eq!(
        apply_site(&service, &mut servers, &plan, &token, &data, &client).unwrap(),
        receipt
    );
    drop(service);
    let reopened = SqliteEnvironmentStore::new(db, None);
    let snapshot = reopened.load().unwrap();
    assert_eq!(snapshot.php_sites.len(), 1);
    assert!(servers.list().unwrap().is_empty());
    let site = &snapshot.php_sites[0];
    let view = |site: &PhpSite, snapshot: &EnvironmentSnapshot| {
        site_view(&LocalServers::default(), site, snapshot, &data, &client)
    };
    assert_eq!(site.id, id);
    let legacy = view(site, &snapshot);
    assert!(legacy.problem.is_none() && !legacy.can_diagnose);
    assert!(php_files::protect_saved_sites(&snapshot.php_sites, &root.join("demo")).is_err());
    let mut project_site = site.clone();
    let project_root = root.join("demo");
    let ini = project_root.join("config").join("shop.ini");
    fs::create_dir_all(ini.parent().unwrap()).unwrap();
    fs::write(&ini, "memory_limit=78M").unwrap();
    project_site.project = Some(cxszn_menv_core::domain::PhpSiteProject {
        project_root: project_root.to_string_lossy().into_owned(),
        run_directory: "public".into(),
        framework: "php".into(),
        server_mode: "php".into(),
        ini_mode: "custom".into(),
        ini_path: Some(ini.to_string_lossy().into_owned()),
    });
    assert!(php_files::protect_saved_sites(
        std::slice::from_ref(&project_site),
        &project_root.join("vendor")
    )
    .is_err());
    assert!(view(&project_site, &snapshot).problem.is_none());
    let mut minimal = project_site.clone();
    let project = minimal.project.as_mut().unwrap();
    project.ini_mode = "minimal".into();
    project.ini_path = None;
    let minimal = view(&minimal, &snapshot);
    assert!(minimal.problem.is_none() && !minimal.can_diagnose);
    let mut recommended = project_site.clone();
    let recommended_ini = project_root.join(".cxszn_menv/php.ini");
    fs::create_dir(recommended_ini.parent().unwrap()).unwrap();
    fs::write(&recommended_ini, "memory_limit=64M").unwrap();
    recommended.project.as_mut().unwrap().ini_path =
        Some(recommended_ini.to_string_lossy().into_owned());
    assert_eq!(
        website_project::validate_saved(
            &servers,
            &snapshot,
            &recommended,
            &data,
            &client,
            true,
            false,
        )
        .unwrap()
        .ini,
        Some(recommended_ini)
    );
    let exposed_ini = public.join(".cxszn_menv/php.ini");
    fs::create_dir(exposed_ini.parent().unwrap()).unwrap();
    fs::write(&exposed_ini, "memory_limit=32M").unwrap();
    for candidate in [site, &recommended] {
        assert!(matches!(
            website_project::validate_saved(
                &servers, &snapshot, candidate, &data, &client, true, false,
            ),
            Err(PortError::InvalidPath(message)) if message.contains(".cxszn_menv")
        ));
        assert!(!view(candidate, &snapshot).can_diagnose);
    }
    fs::remove_file(exposed_ini).unwrap();
    let mut narrowed = snapshot.clone();
    narrowed.php_sites[0].docroot = project_root.to_string_lossy().into_owned();
    assert!(view(&project_site, &narrowed).problem.is_none());
    narrowed.php_sites[0].id = "other-site".into();
    assert!(view(&project_site, &narrowed).problem.is_some());
    let mut unsafe_site = project_site.clone();
    let public_ini = public.join("development.ini");
    fs::write(&public_ini, "memory_limit=88M").unwrap();
    unsafe_site.project.as_mut().unwrap().ini_path =
        Some(public_ini.to_string_lossy().into_owned());
    assert!(!view(&unsafe_site, &snapshot).can_diagnose);
    fs::remove_file(&ini).unwrap();
    let serialized = serde_json::to_value(view(&project_site, &snapshot)).unwrap();
    assert_eq!(serialized["canDiagnose"], true);
    assert!(serialized["problem"].is_string());
    fs::create_dir(&ini).unwrap();
    assert!(!view(&project_site, &snapshot).can_diagnose);
    fs::remove_dir(&ini).unwrap();
    let project = project_site.project.as_mut().unwrap();
    project.ini_mode = "version".into();
    project.ini_path = None;
    let missing = view(&project_site, &snapshot);
    assert!(missing.problem.is_some() && missing.can_diagnose);
    let app = project_root.join("composer.json");
    fs::write(&app, r#"{"require":{"php":"^8.6"}}"#).unwrap();
    assert!(!view(&project_site, &snapshot).can_diagnose);
    fs::remove_file(app).unwrap();
    project_site.port = 6000;
    project_site.project = None;
    let blocked = view(&project_site, &snapshot);
    assert!(blocked.problem.unwrap().contains("6000") && !blocked.can_diagnose);
    // An existing file is not proof that the saved version can still be launched.
    assert_eq!(
        start_saved(
            &mut servers,
            &snapshot,
            &id,
            &data,
            &client,
            &key(),
            StartMode::Normal
        )
        .unwrap_err(),
        ApplicationError::Port(PortError::PhpSiteBindingUnavailable)
    );
    assert!(servers.list().unwrap().is_empty());
    fs::remove_file(executable).unwrap();
    let unavailable = view(site, &snapshot);
    assert!(unavailable.problem.unwrap().contains("PHP") && !unavailable.can_diagnose);
    let service = Orchestrator::new(reopened.clone()).with_confirmation_store(reopened.clone());
    let remove = plan_site(
        &service,
        &mut servers,
        None,
        Some(id),
        key(),
        &data,
        &client,
    )
    .unwrap();
    let token = service.issue_confirmation_token(&remove).unwrap();
    apply_site(&service, &mut servers, &remove, &token, &data, &client).unwrap();
    assert!(reopened.load().unwrap().php_sites.is_empty());
    assert_eq!(fs::read(public.join("index.php")).unwrap(), b"keep");
    fs::remove_dir_all(root).unwrap();
}
