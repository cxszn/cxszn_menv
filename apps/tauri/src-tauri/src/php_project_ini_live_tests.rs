use super::*;
use crate::local_ini_live_tests::{copy_php_tree, install_once, isolated_root};
use cxszn_menv_core::{
    application::{
        BackupSourceBinding, ChangeAction, ChangePlan, ChangeRequest, IniSaveOptions, Orchestrator,
        PhpIniResult,
    },
    domain::{Architecture, RuntimeId, RuntimeRecord, RuntimeSource},
    ports::EnvironmentStore,
    windows::{catalog, console::background_command, SqliteEnvironmentStore},
};
use std::fs;
use uuid::Uuid;

fn source(ini: &PhpIniResult) -> Option<BackupSourceBinding> {
    ini.path
        .clone()
        .zip(ini.source_sha256.clone())
        .map(|(path, sha256)| BackupSourceBinding { path, sha256 })
}

fn assert_php(executable: &Path, ini: &Path, memory: &str, curl: bool) {
    let output = background_command(executable)
        .current_dir(ini.parent().unwrap())
        .env_remove("PHPRC")
        .env("PHP_INI_SCAN_DIR", "")
        .arg("-c")
        .arg(ini)
        .args([
            "-r",
            "echo PHP_VERSION, '|', ini_get('memory_limit'), '|', (int)extension_loaded('curl'), '|', php_ini_loaded_file();",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "PHP probe failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let (values, loaded) = stdout.rsplit_once('|').unwrap();
    assert_eq!(values, format!("8.5.11|{memory}|{}", u8::from(curl)));
    assert_eq!(
        fs::canonicalize(loaded).unwrap(),
        fs::canonicalize(ini).unwrap()
    );
}

#[test]
#[ignore = "requires MENV_LIVE_PROJECT_INI=1 and an isolated MENV_LOCAL_INI_ROOT"]
fn live_project_ini() {
    assert_eq!(std::env::var("MENV_LIVE_PROJECT_INI").as_deref(), Ok("1"));
    let root = isolated_root("MENV_LOCAL_INI_ROOT");
    let catalog = catalog::embedded_php_catalog().unwrap();
    let artifact = "php-8.5.11-nts-x64";
    let spec = catalog::create_client_php_install_spec(
        &catalog,
        artifact,
        &root.join("data"),
        &root.join("client"),
    )
    .unwrap();
    let seed = install_once(&root, artifact, &spec);
    let seed_ini = seed.with_file_name("php.ini");
    let installed = fs::read(&seed_ini).unwrap();

    let run = root.join(format!("project-ini-{}", Uuid::new_v4()));
    fs::create_dir(&run).unwrap();
    println!("PHP 网站配置验收目录 {}", run.display());
    let data = run.join("data");
    let client = run.join("client");
    let distribution = run.join("external-php");
    copy_php_tree(seed.parent().unwrap(), &distribution);
    let executable = distribution.join("php.exe");
    let version_ini = distribution.join("php.ini");
    let extension_dir = distribution.join("ext");
    assert!(extension_dir.join("php_curl.dll").is_file());

    let version_store = WindowsPhpIniBackupStore {
        data_root: data.clone(),
    };
    let store = SqliteEnvironmentStore::new(data.join("state-rust.sqlite3"), None);
    let service = Orchestrator::new(store.clone()).with_confirmation_store(store.clone());
    let id = RuntimeId::windows_php(executable.to_str().unwrap()).unwrap();
    let runtime = RuntimeRecord::discovered(
        id.clone(),
        RuntimeFamily::Php,
        "8.5.11",
        Architecture::X64,
        executable.to_str().unwrap(),
        RuntimeSource::Manual,
    );
    store
        .save(&EnvironmentSnapshot {
            runtimes: vec![runtime],
            ..Default::default()
        })
        .unwrap();
    let servers = LocalServers::default();
    let request = || ChangeRequest {
        action: ChangeAction::SaveIni,
        family: RuntimeFamily::Php,
        runtime_id: Some(id.clone()),
        target_runtime_id: None,
        idempotency_key: Uuid::new_v4().to_string(),
        actor: "isolated-live-test".into(),
    };
    let read_version = || service.read_php_ini(id.as_str(), &version_store).unwrap();
    let plan_version = |read: &PhpIniResult, content: &str| {
        assert!(matches!(
            service.plan_php_ini_save(request(), source(read), content, &version_store),
            Err(ApplicationError::ConfirmationRequired)
        ));
        let plan = service
            .plan_php_ini_save_with_options(
                request(),
                source(read),
                content,
                &version_store,
                IniSaveOptions {
                    external_confirmed: true,
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(plan.ini_save.as_ref().unwrap().external);
        plan
    };
    let save = |plan: &ChangePlan, files: &dyn PhpIniStore, content: &str| {
        service.validate_php_ini_save_plan(plan, files).unwrap();
        assert!(matches!(
            service.apply_php_ini_save(plan, None, content, files),
            Err(ApplicationError::ConfirmationRequired)
        ));
        let token = service.issue_confirmation_token(plan).unwrap();
        service
            .apply_php_ini_save(plan, Some(&token), content, files)
            .unwrap()
    };

    let version_content = format!(
        "[PHP]\r\nmemory_limit=192M\r\nextension_dir=\"{}\"\r\n;extension=curl\r\n",
        extension_dir.display()
    );
    let plan = plan_version(&read_version(), &version_content);
    let result = save(&plan, &version_store, &version_content);
    assert_eq!(Path::new(&result.path), version_ini);
    assert_eq!(fs::read(result.backup_path.unwrap()).unwrap(), installed);
    let version_runtime = store.load().unwrap().runtimes.remove(0);

    let project = |name: &str| {
        let project_root = run.join(name);
        let public = project_root.join("public");
        fs::create_dir_all(&public).unwrap();
        fs::write(public.join("index.php"), "<?php").unwrap();
        PhpIniProject {
            project_root: project_root.to_str().unwrap().into(),
            run_directory: "public".into(),
        }
    };
    let resolve = |project: &PhpIniProject| {
        let snapshot = service.get_environment_state().unwrap();
        project_store(project, id.as_str(), &snapshot, &servers, &data, &client).unwrap()
    };
    let site = project("site");
    let target = Path::new(&site.project_root)
        .join(".cxszn_menv")
        .join("php.ini");
    let files = resolve(&site);
    let read = service.read_php_ini(id.as_str(), &files).unwrap();
    assert_eq!(read.project.as_ref(), Some(&site));
    assert_eq!(Path::new(&read.target_path), target);
    assert!(read.path.is_none() && read.content.is_empty() && !target.parent().unwrap().exists());
    assert!(read.extensions.iter().any(|name| name == "php_curl.dll"));
    let template = read.template.unwrap();
    assert_eq!(Path::new(&template.path), version_ini);
    assert_eq!(template.content, version_content);
    let plan = service
        .plan_php_ini_save(request(), None, &template.content, &files)
        .unwrap();
    let binding = plan.ini_save.as_ref().unwrap();
    assert_eq!(binding.project.as_ref(), Some(&site));
    assert!(!binding.external);
    let bound_template = binding.template.as_ref().unwrap();
    assert_eq!(bound_template.path, template.path);
    assert_eq!(bound_template.sha256, template.sha256);
    let result = save(&plan, &files, &template.content);
    assert_eq!(Path::new(&result.path), target);
    assert!(result.backup_path.is_none());
    assert_eq!(fs::read(&target).unwrap(), version_content.as_bytes());
    assert_php(&executable, &target, "192M", false);

    let read = service.read_php_ini(id.as_str(), &files).unwrap();
    let edited = read
        .content
        .replace("192M", "224M")
        .replace(";extension=curl", "extension=curl");
    let plan = service
        .plan_php_ini_save(request(), source(&read), &edited, &files)
        .unwrap();
    let result = save(&plan, &files, &edited);
    let backup = PathBuf::from(result.backup_path.unwrap());
    assert!(backup.starts_with(data.join("backups").join("php-ini")));
    assert_eq!(fs::read(backup).unwrap(), version_content.as_bytes());
    assert_eq!(fs::read(&target).unwrap(), edited.as_bytes());
    assert_php(&executable, &target, "224M", true);
    assert_eq!(fs::read(&version_ini).unwrap(), version_content.as_bytes());
    assert_php(&executable, &version_ini, "192M", false);
    assert_eq!(store.load().unwrap().runtimes, [version_runtime]);

    let saved_version = version_ini.with_file_name("original-test-php.ini");
    fs::rename(&version_ini, &saved_version).unwrap();
    let pending = resolve(&project("pending-site"));
    let missing_project = service.read_php_ini(id.as_str(), &pending).unwrap();
    assert!(missing_project.path.is_none() && missing_project.template.is_none());
    assert!(matches!(
        service.plan_php_ini_save(request(), None, "", &pending),
        Err(ApplicationError::StateChanged)
    ));
    assert!(!Path::new(&missing_project.target_path).exists());

    let read = read_version();
    assert!(read.path.is_none() && read.content.is_empty() && !version_ini.exists());
    let template = read.template.as_ref().unwrap();
    let development = distribution.join("php.ini-development");
    let distribution_template = fs::read(&development).unwrap();
    assert_eq!(Path::new(&template.path), development);
    assert!(template
        .content
        .contains(&format!("extension_dir = \"{}\"", extension_dir.display())));
    let plan = plan_version(&read, &template.content);
    assert_eq!(
        plan.ini_save
            .as_ref()
            .unwrap()
            .template
            .as_ref()
            .unwrap()
            .path,
        template.path
    );
    assert!(save(&plan, &version_store, &template.content)
        .backup_path
        .is_none());
    assert_eq!(fs::read(&version_ini).unwrap(), template.content.as_bytes());
    assert_eq!(fs::read(&development).unwrap(), distribution_template);

    fs::rename(
        &version_ini,
        version_ini.with_file_name("created-from-template.ini"),
    )
    .unwrap();
    for name in ["php.ini-development", "php.ini-production"] {
        let file = distribution.join(name);
        fs::rename(&file, file.with_file_name(format!("{name}.retained"))).unwrap();
    }
    let read = read_version();
    assert!(read.path.is_none() && read.template.is_none() && read.content.is_empty());
    let plan = plan_version(&read, "");
    assert!(plan.ini_save.as_ref().unwrap().template.is_none());
    assert!(save(&plan, &version_store, "").backup_path.is_none());
    assert_eq!(fs::read(&version_ini).unwrap(), b"");
    assert_eq!(
        fs::read(&saved_version).unwrap(),
        version_content.as_bytes()
    );
    assert_eq!(fs::read(&seed_ini).unwrap(), installed);
    assert_eq!(fs::read(&target).unwrap(), edited.as_bytes());
}
