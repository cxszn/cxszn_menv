use super::*;
use std::{fs, path::PathBuf};

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv extension requirements {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), bytes).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn maps_the_native_probe_opcache_name_to_composer() {
    let root = Project::new();
    root.write(
        "composer.json",
        r#"{"require":{"ext-zend-opcache":"*","ext-opcache":"*"}}"#,
    );
    let modules = BTreeMap::from([("opcache".into(), "8.5.14".into())]);
    let result = check(&root.0, false, &modules).unwrap();
    assert_eq!(result.requirements.len(), 2);
    assert!(result
        .requirements
        .iter()
        .all(|r| r.status == RequirementStatus::Satisfied));
}

#[test]
fn checks_composer_requirements_and_keeps_development_requirements_separate() {
    let project = Project::new();
    project.write(
        "composer.json",
        r#"{
          "require":{"ext-curl":"^8.1 || ^9","ext-pdo_mysql":"*","ext-redis":"^6.1","php":"^8.3"},
          "require-dev":{"ext-xdebug":"3.3.*","ext-mbstring":"*"},
          "scripts":{"post-install-cmd":"must-not-run"},
          "config":{"platform":{"ext-pdo_mysql":"8.3.0"}}
        }"#,
    );
    project.write(
        "composer.lock",
        r#"{
          "packages":[{"name":"sample/runtime","require":{"ext-curl":">=8.2 <9","ext-zend-opcache":"*","ext-redis":"dev-main","ext-json":"^1.0","ext-mbstring":"*"},"require-dev":{"ext-foo":"*"}}],
          "packages-dev":[{"name":"sample/testing","require":{"ext-dom":"*","ext-mbstring":"*"}}]
        }"#,
    );
    project.write(".env", "SENTINEL=never-read");
    let modules = [
        ("curl", "8.3"),
        ("redis", "5.3.0"),
        ("json", ""),
        ("Zend OPcache", ""),
    ]
    .into_iter()
    .map(|(name, version)| (name.into(), version.into()))
    .collect();
    let report = check(&project.0, false, &modules).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.requirements.len(), 12);
    let find = |extension, source| {
        report
            .requirements
            .iter()
            .find(|row| row.extension == extension && row.source.contains(source))
            .unwrap()
    };
    assert_eq!(
        find("curl", "composer.json").status,
        RequirementStatus::Satisfied
    );
    assert_eq!(find("curl", "sample/runtime").constraint, ">=8.2 <9");
    assert_eq!(
        find("pdo_mysql", "composer.json").status,
        RequirementStatus::Missing
    );
    assert_eq!(
        find("redis", "composer.json").status,
        RequirementStatus::VersionMismatch
    );
    assert_eq!(
        find("redis", "sample/runtime").status,
        RequirementStatus::NeedsReview
    );
    assert_eq!(
        find("json", "sample/runtime").status,
        RequirementStatus::NeedsReview
    );
    assert_eq!(
        find("zend-opcache", "sample/runtime").status,
        RequirementStatus::Satisfied
    );
    assert!(find("xdebug", "composer.json").dev_only);
    assert!(find("dom", "sample/testing").dev_only);
    assert!(!find("mbstring", "sample/runtime").dev_only);
    let json = serde_json::to_string(&report).unwrap();
    assert!(json.contains("\"devOnly\":true"));
    assert!(json.contains("\"status\":\"versionMismatch\""));
    assert!(!json.contains("SENTINEL"));
}

#[test]
fn keeps_laravel_requirements_when_manifests_are_missing_or_invalid() {
    let project = Project::new();
    let report = check(&project.0, true, &BTreeMap::new()).unwrap();
    assert!(report
        .warnings
        .iter()
        .any(|message| message.contains("composer.json")));
    assert_eq!(report.requirements.len(), 13);
    assert!(report.requirements.iter().all(|row| {
        row.status == RequirementStatus::Missing && row.source.contains("12/13") && !row.dev_only
    }));

    project.write("composer.json", r#"{"require":{"ext-curl":"*"}}"#);
    let report = check(&project.0, false, &BTreeMap::new()).unwrap();
    assert_eq!(report.requirements.len(), 1);
    assert!(report
        .warnings
        .iter()
        .any(|message| message.contains("composer.lock")));

    project.write("composer.json", "{");
    project.write("composer.lock", "[");
    let report = check(&project.0, true, &BTreeMap::new()).unwrap();
    assert_eq!(report.warnings.len(), 2);
    assert_eq!(report.requirements.len(), 13);
}

#[test]
fn rejects_oversize_and_reparse_metadata() {
    let project = Project::new();
    project.write("composer.json", "{}");
    let lock = project.0.join("composer.lock");
    fs::File::create(&lock)
        .unwrap()
        .set_len(16 * 1024 * 1024)
        .unwrap();
    let report = check(&project.0, false, &BTreeMap::new()).unwrap();
    assert!(report
        .warnings
        .iter()
        .any(|message| message.contains("8 MiB")));
    fs::remove_file(&lock).unwrap();

    project.write(
        "outside-lock",
        r#"{"packages":[{"name":"sample/linked","require":{"ext-redis":"*"}}]}"#,
    );
    if std::os::windows::fs::symlink_file(project.0.join("outside-lock"), &lock).is_err() {
        let target = project.0.join("outside");
        fs::create_dir(&target).unwrap();
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = std::process::Command::new(powershell)
            .args(["-NoProfile", "-NonInteractive", "-Command", "New-Item -ItemType Junction -Path $env:MENV_TEST_LINK -Target $env:MENV_TEST_TARGET -ErrorAction Stop"])
            .env("MENV_TEST_LINK", &lock)
            .env("MENV_TEST_TARGET", &target)
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let report = check(&project.0, false, &BTreeMap::new()).unwrap();
    assert!(report.requirements.is_empty());
    assert_eq!(report.warnings.len(), 1);
    assert!(matches!(
        check(&lock, false, &BTreeMap::new()),
        Err(PortError::InvalidPath(_))
    ));
}
