use super::*;

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv site project {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) {
        let file = self.0.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn recommends_laravel_public_and_reports_php_and_composer_status() {
    let project = Project::new();
    project.write(
        "composer.json",
        r#"{"require":{"php":"^8.3 || ~7.4.0","laravel/framework":"^12.0"}}"#,
    );
    project.write("public/index.php", "<?php");
    project.write("vendor/autoload.php", "<?php");
    project.write(
        "vendor/laravel/framework/src/Illuminate/Foundation/resources/server.php",
        "<?php",
    );
    project.write(".env", "SENTINEL=should-not-appear");

    let report = inspect(&project.0, None, Some("8.4.2")).unwrap();
    assert_eq!(report.framework, "laravel");
    assert_eq!(report.run_directory, "public");
    assert_eq!(report.directories, [".", "public"]);
    assert_eq!(
        report.docroot,
        resolve_docroot(&project.0, "public")
            .unwrap()
            .to_str()
            .unwrap()
    );
    assert_eq!(report.entry.as_deref(), Some("index.php"));
    assert_eq!(report.php_requirement.as_deref(), Some("^8.3 || ~7.4.0"));
    assert_eq!(report.php_compatible, Some(true));
    assert_eq!(report.composer_ready, Some(true));
    assert!(report.laravel_router.is_some());
    assert!(report.blockers.is_empty());
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["runDirectory"], "public");
    assert!(!json.to_string().contains("SENTINEL"));

    let incompatible = inspect(&project.0, Some("public"), Some("8.2.0")).unwrap();
    assert_eq!(incompatible.php_compatible, Some(false));
    assert!(incompatible
        .blockers
        .iter()
        .any(|issue| issue.contains("PHP")));
    assert!(matches!(
        inspect(&project.0, Some("."), None),
        Err(PortError::InvalidPath(_))
    ));
    assert!(matches!(
        resolve_docroot(&project.0, "."),
        Err(PortError::InvalidPath(_))
    ));
}

#[test]
fn recognizes_frameworks_and_existing_document_roots() {
    let project = Project::new();
    for (framework, package, expected) in [
        ("thinkphp", "topthink/framework", "public"),
        ("symfony", "symfony/framework-bundle", "public"),
        ("yii2", "yiisoft/yii2", "frontend/web"),
        ("codeigniter", "codeigniter4/framework", "public"),
    ] {
        let root = project.0.join(framework);
        project.write(
            &format!("{framework}/composer.json"),
            format!(r#"{{"require":{{"{package}":"*"}}}}"#),
        );
        project.write(&format!("{framework}/{expected}/index.php"), "<?php");
        let report = inspect(&root, None, None).unwrap();
        assert_eq!(report.framework, framework);
        assert_eq!(report.run_directory, expected);
        assert!(report
            .directories
            .iter()
            .any(|directory| directory == expected));
        assert_eq!(report.composer_ready, Some(false));
        assert!(report
            .blockers
            .iter()
            .any(|issue| issue.contains("vendor/autoload.php")));
    }
    project.write("wordpress/wp-settings.php", "<?php");
    project.write("wordpress/wp-includes/version.php", "<?php");
    project.write("wordpress/index.php", "<?php");
    let wordpress = inspect(&project.0.join("wordpress"), None, None).unwrap();
    assert_eq!(wordpress.framework, "wordpress");
    assert_eq!(wordpress.run_directory, ".");
    assert!(wordpress.blockers.is_empty());

    project.write("native/index.php", "<?php");
    assert_eq!(
        inspect(&project.0.join("native"), None, None)
            .unwrap()
            .framework,
        "php"
    );
    project.write("static/index.html", "ready");
    let custom = inspect(&project.0.join("static"), None, None).unwrap();
    assert_eq!(custom.framework, "custom");
    assert_eq!(custom.entry.as_deref(), Some("index.html"));
}

#[test]
fn rejects_sensitive_ancestors_supplied_as_absolute_project_roots() {
    let project = Project::new();
    for name in [
        ".git/objects",
        "vendor/acme/pkg",
        "node_modules/tool/public",
        ".svn/text-base",
    ] {
        let target = project.0.join(name);
        fs::create_dir_all(&target).unwrap();
        assert!(inspect(&target, Some("."), None).is_err(), "{name}");
        assert!(resolve_docroot(&target, ".").is_err());
    }
    project.write("App/Projects/Demo/index.php", "<?php");
    assert!(inspect(&project.0.join("App/Projects/Demo"), None, None).is_ok());
}

#[test]
fn keeps_project_php_ini_outside_website_roots() {
    let project = Project::new();
    let settings = ".CXSZN_MENV";
    fs::create_dir(project.0.join(settings)).unwrap();
    assert!(inspect(&project.0, Some("."), None).is_ok());
    assert!(resolve_docroot(&project.0, ".").is_ok());

    project.write(".CXSZN_MENV/PHP.INI", "memory_limit=64M");
    project.write(".CXSZN_MENV/nested/index.php", "<?php");
    project.write("public/index.php", "<?php");
    for (base, directory) in [
        (project.0.clone(), "."),
        (project.0.clone(), ".cxszn_menv/nested"),
        (project.0.join(settings), "."),
        (project.0.join(settings).join("nested"), "."),
    ] {
        for result in [
            inspect(&base, Some(directory), None).map(|_| ()),
            resolve_docroot(&base, directory).map(|_| ()),
        ] {
            assert!(
                matches!(result, Err(PortError::InvalidPath(message))
                    if message.contains(".cxszn_menv") && message.contains("public")),
                "{base:?} {directory:?}"
            );
        }
    }
    let report = inspect(&project.0, None, None).unwrap();
    assert_eq!(report.run_directory, "public");
    assert_eq!(report.directories, [".", "public"]);
    assert!(resolve_docroot(&project.0, "public").is_ok());
    project.write("public/.cxszn_menv/php.ini", "memory_limit=32M");
    assert!(inspect(&project.0, None, None).is_err());
    assert!(resolve_docroot(&project.0, "public").is_err());
}

#[test]
fn rejects_dangerous_directories_and_limits_candidates() {
    let project = Project::new();
    project.write("frontend/web/index.php", "<?php");
    project.write("public/vendor/example/index.php", "<?php");
    for dir in [".git", "config", "node_modules", "private", "storage"] {
        fs::create_dir(project.0.join(dir)).unwrap();
        assert!(resolve_docroot(&project.0, dir).is_err(), "{dir}");
    }
    for dir in [
        "",
        "..",
        "public/../frontend",
        r"\frontend",
        r"C:\Windows",
        "public/vendor/example",
        "frontend/web.",
        "missing",
    ] {
        assert!(resolve_docroot(&project.0, dir).is_err(), "{dir}");
    }
    assert!(resolve_docroot(project.0.ancestors().last().unwrap(), ".").is_err());
    let report = inspect(&project.0, Some(r"FRONTEND\WEB"), None).unwrap();
    assert_eq!(report.run_directory, "frontend/web");
    assert_eq!(
        report.directories,
        [".", "frontend", "frontend/web", "public"]
    );

    for index in 0..100 {
        fs::create_dir(project.0.join(format!("folder{index:03}"))).unwrap();
    }
    assert!(
        inspect(&project.0, Some("frontend/web"), None)
            .unwrap()
            .directories
            .len()
            <= 64
    );
}

#[test]
fn rejects_reparse_points_in_run_directory_and_router_path() {
    let project = Project::new();
    project.write("outside/server.php", "<?php");
    project.write("site/artisan", "<?php");
    project.write("site/bootstrap/app.php", "<?php");
    project.write("site/public/index.php", "<?php");
    project.write("site/vendor/autoload.php", "<?php");
    for link in [
        "site/linked",
        "site/vendor/laravel/framework/src/Illuminate/Foundation/resources",
        "other/.cxszn_menv",
    ] {
        let path = project.0.join(link);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = std::process::Command::new(powershell)
            .args(["-NoProfile", "-NonInteractive", "-Command", "New-Item -ItemType Junction -Path $env:MENV_TEST_LINK -Target $env:MENV_TEST_TARGET -ErrorAction Stop"])
            .env("MENV_TEST_LINK", &path)
            .env("MENV_TEST_TARGET", project.0.join("outside"))
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let root = project.0.join("site");
    assert!(resolve_docroot(&root, "linked").is_err());
    assert!(resolve_docroot(&root.join("linked"), ".").is_err());
    assert!(matches!(
        resolve_docroot(&project.0.join("other"), "."),
        Err(PortError::InvalidPath(message)) if message.contains(".cxszn_menv")
    ));
    let report = inspect(&root, None, None).unwrap();
    assert_eq!(report.framework, "laravel");
    assert_eq!(report.laravel_router, None);
    assert!(report
        .warnings
        .iter()
        .any(|warning| warning.contains("server.php")));
    assert_eq!(report.directories, [".", "public"]);
}

#[test]
fn oversized_composer_and_unknown_constraints_are_reported_without_guessing() {
    let project = Project::new();
    project.write("public/index.php", "<?php");
    project.write("composer.json", vec![b' '; 1024 * 1024 + 1]);
    let oversized = inspect(&project.0, Some("public"), Some("8.3.1")).unwrap();
    assert!(oversized.php_requirement.is_none());
    assert!(oversized
        .warnings
        .iter()
        .any(|warning| warning.contains("composer.json")));
    project.write("composer.json", r#"{"require":{"php":"dev-master"}}"#);
    project.write("vendor/autoload.php", "<?php");
    let unknown = inspect(&project.0, Some("public"), Some("8.3.1")).unwrap();
    assert_eq!(unknown.php_compatible, None);
    assert!(unknown.blockers.is_empty());
}

#[test]
fn never_falls_back_to_a_framework_project_root_or_exposes_config_in_a_child() {
    let project = Project::new();
    project.write("artisan", "<?php");
    project.write("bootstrap/app.php", "<?php");
    let Err(PortError::InvalidPath(message)) = inspect(&project.0, None, None) else {
        panic!("a missing public directory must prevent automatic selection");
    };
    assert!(message.contains("public"));
    assert!(matches!(
        resolve_docroot(&project.0, "."),
        Err(PortError::InvalidPath(_))
    ));
    project.write("public/index.php", "<?php");
    project.write("public/.env.local", "SENTINEL=should-not-appear");
    let Err(PortError::InvalidPath(message)) = resolve_docroot(&project.0, "public") else {
        panic!("an environment file in the document root must prevent selection");
    };
    assert!(message.contains(".env.local"));
    assert!(!message.contains("SENTINEL"));
}

#[test]
fn matches_common_composer_constraint_boundaries() {
    for (requirement, version, expected) in [
        ("^8.3", "8.3.0", Some(true)),
        ("^8.3", "9.0.0", Some(false)),
        ("~8.3.1", "8.4.0", Some(false)),
        ("~8.3", "8.9.0", Some(true)),
        (">= 7.4, < 8.0 || >=8.3 <9.0", "8.0.0", Some(false)),
        (">= 7.4, < 8.0 || >=8.3 <9.0", "8.3.0", Some(true)),
        (">= 7.4 , < 8.0", "7.4.0", Some(true)),
        ("8.2 - 8.3", "8.3.9", Some(true)),
        ("8.2 - 8.3", "8.4.0", Some(false)),
        ("8.3.*", "8.3.12", Some(true)),
        ("8.3", "8.3.1", Some(false)),
        (">=8.3 <9.0 @stable", "8.4.0", None),
        ("^7.4 || dev-master", "8.3.0", None),
        ("^8.3", "8.3.0RC1", None),
    ] {
        assert_eq!(
            php_compatibility(requirement, version),
            expected,
            "{requirement} on {version}"
        );
    }
}
