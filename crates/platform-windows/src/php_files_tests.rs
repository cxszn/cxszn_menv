use super::*;

const PLAN: &str = "dea570f3-b5e3-4a68-abc2-04574906d33c";
const BACKUP: &str = "1a086b76-66a5-423a-88cd-8d7b1bfd9b81";
const VERSION: &str = "8.4.29";

struct Fixture {
    root: PathBuf,
    store: WindowsPhpFileStore,
    source: PathBuf,
    dest: PathBuf,
    ini: PathBuf,
    other: PathBuf,
    journal: PathBuf,
    backup: PathBuf,
}

fn write(path: &Path, bytes: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv-php-files-{}-{:?}-{}",
            std::process::id(),
            std::thread::current().id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        let store = WindowsPhpFileStore {
            client_dir: root.join("MEnv Client"),
            data_root: root.join("data"),
        };
        let source = store.data_root.join(r"versions\php\8.4.29\x86_64");
        let dest = store.client_dir.join(r"env\php\8.4.29");
        let ini = php_ini_path(&store.data_root, &source.join("php.exe")).unwrap();
        let other = store.data_root.join(r"backups\php-ini\orphan.php.ini.bak");
        let backup = other.with_file_name(format!("{BACKUP}.php.ini.bak"));
        let journal = store.data_root.join(r"operations\php\8.4.29\install.jsonl");
        write(&source.join("php.exe"), b"php");
        write(&source.join(r"ext\php_lib.dll"), b"library");
        write(
            &source.join("php.ini"),
            format!(
                "zend_extension='{}\\ext\\php_lib.dll'\r\n",
                source.display()
            ),
        );
        write(&backup, b"backup");
        write(&other, b"untouched");
        let record = serde_json::json!({
            "schemaVersion": "1", "stage": "registered", "managedDirectory": source,
            "fileName": "php-8.4.29-nts-Win32-vs17-x64.zip", "expectedSha256": "a".repeat(64),
            "updatedAtEpochSeconds": 1, "error": null,
        });
        write(&journal, format!("{record}\n"));
        Self {
            root,
            store,
            source,
            dest,
            ini,
            other,
            journal,
            backup,
        }
    }

    fn inspect(&self, migrate: bool) -> Result<PhpFileChange, PortError> {
        self.store.inspect(
            &self.source.join("php.exe"),
            VERSION,
            migrate,
            &[BACKUP.into()],
        )
    }

    fn external(&self) -> PathBuf {
        let directory = self.root.join(r"App\Env\php\php8.5.11");
        write(&directory.join("php8ts.dll"), b"runtime");
        write(&directory.join("php.ini-development"), b"template");
        write(&directory.join("news.txt"), b"release notes");
        write(&directory.join(r"ext\php_openssl.dll"), b"extension");
        fs::copy(std::env::current_exe().unwrap(), directory.join("php.exe")).unwrap();
        directory
    }

    fn manual(&self, directory: &Path, mode: ManualPhpRemoval) -> Result<PhpFileChange, PortError> {
        self.store
            .inspect_manual(&directory.join("php.exe"), "8.5.11", mode, &[BACKUP.into()])
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.root).unwrap();
    }
}

#[test]
fn manual_unregister_preserves_external_and_legacy_configuration_without_requiring_an_installation()
{
    let f = Fixture::new();
    let manual = f.root.join("shared");
    let exe = manual.join("php.exe");
    let ini = php_ini_path(&f.store.data_root, &exe).unwrap();
    write(&exe, "external");
    write(&manual.join("php.ini"), "external settings");
    write(&ini, "private");
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&exe)
        .unwrap();
    let mut change = f.manual(&manual, ManualPhpRemoval::Unregister).unwrap();
    assert_eq!(change.processes, Some(vec![]));
    assert_eq!(change.manual_removal, Some(ManualPhpRemoval::Unregister));
    assert_eq!(change.install_directory, local_path(&manual).unwrap());
    assert!(change.ini_path.is_none());
    assert!(change.backup_paths.is_empty());
    assert!(change.journal_path.is_none());
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    change.processes = None;
    f.store.finish(&change, PLAN).unwrap();
    drop(lock);
    assert_eq!(fs::read(&ini).unwrap(), b"private");
    assert_eq!(fs::read(&f.backup).unwrap(), b"backup");
    assert!(f.other.is_file() && f.journal.is_file());
    assert_eq!(fs::read(&exe).unwrap(), b"external");
    assert_eq!(
        fs::read(manual.join("php.ini")).unwrap(),
        b"external settings"
    );
    let missing = f.root.join("already removed");
    let mut change = f.manual(&missing, ManualPhpRemoval::Unregister).unwrap();
    assert_eq!(change.source_identity, "registration");
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    change.processes = None;
    f.store.finish(&change, PLAN).unwrap();
    assert!(!missing.exists());
}

#[test]
fn manual_delete_restores_then_retires_only_the_approved_installation() {
    let f = Fixture::new();
    let external = f.external();
    let ini = external.join("php.ini");
    write(&ini, "local configuration");
    let mut change = f
        .manual(&external, ManualPhpRemoval::DeleteDirectory)
        .unwrap();
    assert_eq!(
        change.manual_removal,
        Some(ManualPhpRemoval::DeleteDirectory)
    );
    assert_eq!(change.processes, Some(vec![]));
    assert_eq!(change.ini_path.as_deref(), ini.to_str());
    assert!(change.backup_paths.is_empty());
    assert!(change.journal_path.is_none());
    let failure = PortError::Platform("injected failure".into());
    assert_eq!(
        f.store.apply(&change, PLAN, &mut || Err(failure.clone())),
        Err(failure)
    );
    assert!(external.join("php.exe").is_file() && ini.is_file() && f.backup.is_file());
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    assert!(!external.exists());
    change.processes = None;
    let staged = sibling(&external, PLAN, "retired");
    let moved = f.root.join("displaced");
    fs::rename(&staged, &moved).unwrap();
    fs::rename(moved.join("ext"), &staged).unwrap();
    assert!(f.store.finish(&change, PLAN).is_err());
    fs::rename(&staged, moved.join("ext")).unwrap();
    fs::rename(&moved, &staged).unwrap();
    let added = staged.join("foreign");
    write(&added, "keep");
    assert!(f.store.finish(&change, PLAN).is_err());
    assert_eq!(fs::read(&added).unwrap(), b"keep");
    fs::remove_file(added).unwrap();
    fs::remove_file(staged.join("php.exe")).unwrap();
    f.store.finish(&change, PLAN).unwrap();
    assert!(!staged.exists() && !ini.exists() && f.backup.is_file());
    write(&external.join("php.exe"), "new installation");
    f.store.finish(&change, PLAN).unwrap();
    assert_eq!(
        fs::read(external.join("php.exe")).unwrap(),
        b"new installation"
    );
    assert!(f.journal.is_file() && f.other.is_file());
}

#[test]
fn manual_unregister_keeps_running_php_and_delete_stops_only_the_approved_process() {
    if std::env::current_exe().unwrap().ends_with("php.exe") {
        std::io::stdin().read_line(&mut String::new()).unwrap();
        return;
    }
    let f = Fixture::new();
    let source = f.external();
    let exe = source.join("php.exe");
    let inspect = |mode| f.store.inspect_manual(&exe, "8.5.11", mode, &[]).unwrap();
    let before = inspect(ManualPhpRemoval::DeleteDirectory);
    let mut child = std::process::Command::new(&exe)
        .args(["--exact", "php_files::tests::manual_unregister_keeps_running_php_and_delete_stops_only_the_approved_process"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn().unwrap();
    let unregister = inspect(ManualPhpRemoval::Unregister);
    assert_eq!(unregister.processes, Some(vec![]));
    f.store.apply(&unregister, PLAN, &mut || Ok(())).unwrap();
    assert_eq!(
        f.store.apply(&before, PLAN, &mut || panic!()),
        Err(PortError::PhpProcessesChanged)
    );
    let mut approved = inspect(ManualPhpRemoval::DeleteDirectory);
    let processes = approved.processes.as_deref().unwrap();
    assert_eq!(processes.len(), 1);
    assert_eq!(processes[0].pid, child.id());
    assert!(child.try_wait().unwrap().is_none());
    f.store.apply(&approved, PLAN, &mut || Ok(())).unwrap();
    assert!(!child.wait().unwrap().success());
    approved.processes = None;
    f.store.finish(&approved, PLAN).unwrap();
    assert!(!source.exists());
}

#[test]
fn manual_delete_accepts_only_complete_official_ts_and_nts_directory_names() {
    let f = Fixture::new();
    let external = f.external();
    let delete = |path: &Path| f.manual(path, ManualPhpRemoval::DeleteDirectory);
    for name in [
        "php",
        "php-8.5.11-nts",
        "php-8.5.11-Win32-vs17-x64-copy",
        "php-8.5.11-Win32-bad-x64",
        "php-8.5.11-nts-Win32-vs17-x86",
    ] {
        let dir = external.with_file_name(name);
        fs::rename(&external, &dir).unwrap();
        assert!(delete(&dir).is_err(), "{name}");
        fs::rename(&dir, &external).unwrap();
    }
    let ts = external.with_file_name("php-8.5.11-Win32-vs17-x64");
    fs::rename(&external, &ts).unwrap();
    assert!(delete(&ts).is_ok());
    let nts = external.with_file_name("php-8.5.11-nts-Win32-vs17-x64");
    fs::rename(&ts, &nts).unwrap();
    assert!(delete(&nts).is_err());
    fs::rename(nts.join("php8ts.dll"), nts.join("php8.dll")).unwrap();
    let mut change = delete(&nts).unwrap();
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    change.processes = None;
    f.store.finish(&change, PLAN).unwrap();
    assert!(!nts.exists());
}

#[test]
fn manual_delete_refuses_shared_or_ambiguous_trees_and_forged_cleanup_paths() {
    let f = Fixture::new();
    let external = f.external();
    let delete = |path: &Path| f.manual(path, ManualPhpRemoval::DeleteDirectory);
    let original = delete(&external).unwrap();
    let alias = f.root.join("alias.exe");
    fs::hard_link(external.join("php.exe"), &alias).unwrap();
    assert!(delete(&external).is_err());
    fs::remove_file(alias).unwrap();
    for dir in [
        f.root.join("shared"),
        f.root.join("php8.5.1"),
        f.store.client_dir.join("php8.5.11"),
        f.store.data_root.join("php8.5.11"),
    ] {
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        fs::rename(&external, &dir).unwrap();
        assert!(delete(&dir).is_err(), "{}", dir.display());
        let mut forged = original.clone();
        forged.processes = None;
        forged.install_directory = local_path(&dir).unwrap();
        fs::rename(&dir, sibling(&dir, PLAN, "retired")).unwrap();
        assert!(f.store.finish(&forged, PLAN).is_err());
        fs::rename(sibling(&dir, PLAN, "retired"), &external).unwrap();
    }
    for item in [r"ext\php.exe", r"www\index.php", r".git\config"] {
        write(&external.join(item), "keep");
        assert!(delete(&external).is_err(), "{item}");
        assert!(f.store.apply(&original, PLAN, &mut || panic!()).is_err());
        fs::remove_file(external.join(item)).unwrap();
        if !item.starts_with("ext") {
            fs::remove_dir(external.join(item).parent().unwrap()).unwrap();
        }
    }
    for marker in ["php8ts.dll", "php.ini-development", "php.exe"] {
        let file = external.join(marker);
        let moved = f.root.join(marker);
        fs::rename(&file, &moved).unwrap();
        assert!(delete(&external).is_err(), "{marker}");
        fs::rename(&moved, &file).unwrap();
    }
    write(&external.join("php.exe"), "not a binary");
    assert!(delete(&external).is_err());
    let mut forged = f.manual(&external, ManualPhpRemoval::Unregister).unwrap();
    forged.journal_path = Some(local_path(&f.journal).unwrap());
    assert!(f.store.apply(&forged, PLAN, &mut || panic!()).is_err());
    assert!(f.store.finish(&forged, PLAN).is_err());
    assert!(f.journal.is_file() && f.backup.is_file() && external.is_dir());
}

#[test]
fn migrates_local_ini_with_the_directory_and_preserves_backups_after_uninstall() {
    let f = Fixture::new();
    let change = f.inspect(true).unwrap();
    assert!(!f.dest.exists());
    let new_ini = f.dest.join("php.ini");
    assert_eq!(
        change.ini_path,
        Some(local_path(&f.source.join("php.ini")).unwrap())
    );
    f.store
        .apply(&change, PLAN, &mut || {
            assert_eq!(
                fs::read(f.dest.join(r"ext\php_lib.dll")).unwrap(),
                b"library"
            );
            assert_eq!(
                fs::read_to_string(&new_ini).unwrap(),
                format!(
                    "zend_extension='{}\\ext\\php_lib.dll'\r\n",
                    f.dest.display()
                )
            );
            assert!(!f.source.exists() && !f.ini.exists());
            Ok(())
        })
        .unwrap();
    f.store.finish(&change, PLAN).unwrap();
    assert!(!f.journal.exists());
    assert!(!f.source.parent().unwrap().exists());
    assert!(!f.ini.parent().unwrap().exists());
    assert!(!f.journal.parent().unwrap().exists());
    assert_eq!(fs::read(&f.backup).unwrap(), b"backup");
    assert!(f
        .store
        .inspect(&f.dest.join("php.exe"), VERSION, true, &[])
        .is_err());
    let remove = f
        .store
        .inspect(&f.dest.join("php.exe"), VERSION, false, &[BACKUP.into()])
        .unwrap();
    f.store.apply(&remove, PLAN, &mut || Ok(())).unwrap();
    f.store.finish(&remove, PLAN).unwrap();
    assert!(!new_ini.exists() && !f.dest.exists());
    assert_eq!(fs::read(&f.backup).unwrap(), b"backup");
    assert_eq!(fs::read(&f.other).unwrap(), b"untouched");
    write(&f.dest.join("php.exe"), b"reinstalled");
    write(&new_ini, b"new settings");
    f.store.finish(&remove, PLAN).unwrap();
    assert_eq!(fs::read(new_ini).unwrap(), b"new settings");
    assert_eq!(fs::read(f.dest.join("php.exe")).unwrap(), b"reinstalled");
}

#[test]
fn directory_operations_require_legacy_configuration_resolution_even_after_planning() {
    let f = Fixture::new();
    let migrate = f.inspect(true).unwrap();
    let uninstall = f.inspect(false).unwrap();
    write(&f.ini, "unresolved settings");
    for (plan, migrate) in [(migrate, true), (uninstall, false)] {
        let error = f.inspect(migrate).unwrap_err();
        assert!(error.to_string().contains("配置"));
        assert!(f.store.apply(&plan, PLAN, &mut || panic!()).is_err());
    }
    let external = f.external();
    let mirror = php_ini_path(&f.store.data_root, &external.join("php.exe")).unwrap();
    write(&mirror, b"external legacy");
    assert!(f
        .manual(&external, ManualPhpRemoval::DeleteDirectory)
        .is_err());
    assert!(f.manual(&external, ManualPhpRemoval::Unregister).is_ok());
    assert_eq!(fs::read(&f.ini).unwrap(), b"unresolved settings");
    assert_eq!(fs::read(&mirror).unwrap(), b"external legacy");
    assert!(!f.dest.exists() && f.source.join("php.exe").is_file());

    fs::remove_file(&f.ini).unwrap();
    let plan = f.inspect(true).unwrap();
    let target = php_ini_path(&f.store.data_root, &f.dest.join("php.exe")).unwrap();
    write(&target, b"target legacy");
    assert!(f.inspect(true).is_err());
    assert!(f.store.apply(&plan, PLAN, &mut || panic!()).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"target legacy");
    assert!(!f.dest.exists() && f.source.join("php.exe").is_file());
}

#[test]
fn retains_nonempty_parent_directories_and_mixed_journals() {
    let f = Fixture::new();
    let other_version = f.source.with_file_name("x86");
    let settings = f.ini.with_file_name("saved.ini.tmp");
    let other_log = f.journal.with_file_name("trace.txt");
    write(&other_version.join("php.exe"), b"other");
    write(&settings, b"retained");
    write(&other_log, b"log");
    let original = fs::read_to_string(&f.journal).unwrap();
    let incomplete = original.replace("expectedSha256", "missingDigest");
    write(&f.journal, incomplete);
    assert!(f.inspect(false).unwrap().journal_path.is_none());
    write(&f.journal, original.replace("registered", "staged"));
    assert!(f.inspect(false).unwrap().journal_path.is_none());
    write(&f.journal, format!("{{}}\n{original}"));
    let change = f.inspect(false).unwrap();
    assert!(change.journal_path.is_none());
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    f.store.finish(&change, PLAN).unwrap();
    assert!(f.journal.is_file() && other_log.is_file() && settings.is_file());
    assert!(other_version.join("php.exe").is_file());
}

#[test]
fn commit_failure_restores_all_files_for_both_operations() {
    for migrate in [true, false] {
        let f = Fixture::new();
        let change = f.inspect(migrate).unwrap();
        let ini = f.source.join("php.ini");
        let original = fs::read(&ini).unwrap();
        let err = PortError::Platform("injected commit failure".into());
        let result = f.store.apply(&change, PLAN, &mut || Err(err.clone()));
        assert_eq!(result, Err(err));
        assert!(!f.dest.exists());
        assert!(f.source.join("php.exe").is_file());
        assert_eq!(fs::read(&ini).unwrap(), original);
        assert!(f.backup.is_file() && f.journal.is_file());
        assert_eq!(f.inspect(migrate).unwrap(), change);
    }
}

#[test]
fn uninstall_can_preview_a_busy_executable_but_still_checks_exclusive_access_before_deleting() {
    let f = Fixture::new();
    let lock = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(f.source.join("php.exe"))
        .unwrap();
    let plan = f.inspect(false).unwrap();
    assert_eq!(plan.processes, Some(Vec::new()));
    assert!(f.inspect(true).is_err());
    assert!(f
        .store
        .apply(&plan, PLAN, &mut || panic!("locked file committed"))
        .is_err());
    assert!(f.source.join("php.exe").is_file());
    drop(lock);
    f.store.apply(&plan, PLAN, &mut || Ok(())).unwrap();
    f.store.finish(&plan, PLAN).unwrap();
}

#[test]
fn blocks_collisions_unapproved_files_and_locked_dlls() {
    let f = Fixture::new();
    let change = f.inspect(false).unwrap();
    let locked = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(f.source.join(r"ext\php_lib.dll"))
        .unwrap();
    assert!(f.store.apply(&change, PLAN, &mut || panic!()).is_err());
    drop(locked);
    assert!(f.source.join("php.exe").is_file());
    write(&f.source.join(r"ext\new.dll"), "added");
    assert!(f.store.apply(&change, PLAN, &mut || panic!()).is_err());
    write(&f.dest.join("keep.txt"), "other");
    assert!(f.inspect(true).is_err());
    assert_eq!(fs::read(f.dest.join("keep.txt")).unwrap(), b"other");
}

#[test]
fn rejects_invalid_paths_and_preserves_foreign_jsonl_and_new_install_on_retry() {
    let f = Fixture::new();
    assert!(f.store.inspect(&f.other, VERSION, false, &[]).is_err());
    assert!(f
        .store
        .inspect(&f.source.join("php.exe"), r"..\php", false, &[])
        .is_err());
    write(
        &f.journal,
        r#"{"stage":"registered","managedDirectory":"C:\\external"}"#,
    );
    let change = f.inspect(false).unwrap();
    assert!(change.journal_path.is_none());
    let mut bad = change.clone();
    bad.backup_paths = vec![f.other.to_string_lossy().into_owned()];
    assert!(f.store.apply(&bad, PLAN, &mut || panic!()).is_err());
    assert!(f.store.finish(&bad, PLAN).is_err());
    assert!(f.store.finish(&change, r"..\escape").is_err());
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    write(&f.source.join("php.exe"), b"new install");
    f.store.finish(&change, PLAN).unwrap();
    f.store.finish(&change, PLAN).unwrap();
    assert_eq!(fs::read(f.source.join("php.exe")).unwrap(), b"new install");
    assert!(f.journal.is_file() && f.other.is_file());
}

#[test]
fn remaps_only_active_extension_values_with_a_matching_path_boundary() {
    let ini = "\u{feff}extension_dir = \"c:/oLd/ext\" ; C:\\old\r\n;extension=C:\\old\\ignored.dll\nextension = C:\\old\\ext\\a.dll\nzend_extension='C:\\old\\ext\\b.dll'\nexample=C:\\old\\ext\nextension=C:\\older\\x.dll\nintro=\"multi\nextension=C:\\old\\hidden.dll\nline\"\n";
    let expected = "\u{feff}extension_dir = \"D:\\New Folder\\ext\" ; C:\\old\r\n;extension=C:\\old\\ignored.dll\nextension = \"D:\\New Folder\\ext\\a.dll\"\nzend_extension='D:\\New Folder\\ext\\b.dll'\nexample=C:\\old\\ext\nextension=C:\\older\\x.dll\nintro=\"multi\nextension=C:\\old\\hidden.dll\nline\"\n";
    assert_eq!(relocate_ini(ini, r"C:\old", r"D:\New Folder"), expected);
}

#[test]
fn moves_bootstrap_ca_and_windows_path_lists_without_changing_external_values() {
    let ini = r#"[PHP]
auto_prepend_file = "C:\Old\bootstrap.php" ; C:\Old\keep.txt
auto_append_file='C:\OLD\end.php'
curl.cainfo=C:/old/ca.pem
openssl.cafile = 'C:\old\certs\ca.pem'
openssl.capath = "C:\old\certs"
include_path = ".;D:/external;C:\old\lib;C:\old; c:/old/pear ;C:\older;C:\old\..\outside" ; comment
open_basedir='C:\old;E:/other;C:\old\app'
session.save_path = "2;0600;C:\old\sessions"
;auto_prepend_file=C:\old\ignored
extra="C:\old\unrelated"
"#;
    let expected = r#"[PHP]
auto_prepend_file = "D:\New Folder\bootstrap.php" ; C:\Old\keep.txt
auto_append_file='D:\New Folder\end.php'
curl.cainfo="D:\New Folder\ca.pem"
openssl.cafile = 'D:\New Folder\certs\ca.pem'
openssl.capath = "D:\New Folder\certs"
include_path = ".;D:/external;D:\New Folder\lib;D:\New Folder; D:\New Folder\pear ;C:\older;C:\old\..\outside" ; comment
open_basedir='D:\New Folder;E:/other;D:\New Folder\app'
session.save_path = "2;0600;D:\New Folder\sessions"
;auto_prepend_file=C:\old\ignored
extra="C:\old\unrelated"
"#;
    assert_eq!(relocate_ini(ini, r"C:\old", r"D:\New Folder"), expected);
}

#[test]
fn finishing_retries_only_the_original_quarantine_and_rejects_new_files() {
    let f = Fixture::new();
    let change = f.inspect(false).unwrap();
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    let retired = sibling(&f.source, PLAN, "retired");
    let locked = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(retired.join("php.exe"))
        .unwrap();
    assert!(f.store.finish(&change, PLAN).is_err());
    drop(locked);
    let new_file = retired.join("untouched");
    write(&new_file, b"foreign");
    assert!(f.store.finish(&change, PLAN).is_err());
    assert_eq!(fs::read(&new_file).unwrap(), b"foreign");
    fs::remove_file(new_file).unwrap();
    fs::remove_file(retired.join("php.exe")).unwrap();
    f.store.finish(&change, PLAN).unwrap();
    assert!(!retired.exists() && f.backup.is_file() && !f.journal.exists());
}

#[test]
fn old_cleanup_restores_quarantined_configuration_and_history_without_overwriting() {
    let f = Fixture::new();
    let mut change = f.inspect(false).unwrap();
    write(&f.ini, b"legacy configuration");
    change.ini_path = Some(local_path(&f.ini).unwrap());
    change.backup_paths = vec![local_path(&f.backup).unwrap()];
    change.source_identity = paths(&change)
        .map(|path| identity(path).unwrap())
        .collect::<Vec<_>>()
        .join("|");
    assert!(f.store.apply(&change, PLAN, &mut || panic!()).is_err());
    change.processes = None;
    for path in paths(&change) {
        move_new(path, &sibling(path, PLAN, "retired")).unwrap();
    }
    write(&f.backup, b"new backup");
    let retired_backup = sibling(&f.backup, PLAN, "retired");
    let error = f.store.finish(&change, PLAN).unwrap_err();
    assert!(error.to_string().contains("原位置已有文件"));
    assert!(error.to_string().contains(&*f.backup.to_string_lossy()));
    assert_eq!(fs::read(&f.backup).unwrap(), b"new backup");
    assert_eq!(fs::read(&retired_backup).unwrap(), b"backup");
    assert_eq!(fs::read(&f.ini).unwrap(), b"legacy configuration");
    fs::remove_file(&f.backup).unwrap();
    f.store.finish(&change, PLAN).unwrap();
    f.store.finish(&change, PLAN).unwrap();
    assert_eq!(fs::read(&f.backup).unwrap(), b"backup");
    assert_eq!(fs::read(&f.ini).unwrap(), b"legacy configuration");
    assert!(!retired_backup.exists() && !f.journal.exists() && !f.source.exists());
}

#[test]
fn deletion_rechecks_each_file_and_never_recursively_removes_late_arrivals() {
    for replace in [false, true] {
        let f = Fixture::new();
        let files = inventory(&f.source, Access::Exclusive).unwrap();
        let foreign = f.source.join(if replace { "php.exe" } else { "late.txt" });
        if replace {
            fs::remove_file(&foreign).unwrap();
        }
        write(&foreign, b"keep this");
        assert!(remove_entries(files).is_err());
        assert_eq!(fs::read(foreign).unwrap(), b"keep this");
    }
}

#[test]
fn rollback_never_deletes_a_concurrently_replaced_configuration_or_unrelated_file() {
    let f = Fixture::new();
    let change = f.inspect(true).unwrap();
    let new_ini = f.dest.join("php.ini");
    let keep = f.dest.join("new-file.txt");
    let failure = f
        .store
        .apply(&change, PLAN, &mut || {
            write(&keep, b"foreign");
            fs::remove_file(&new_ini).unwrap();
            write(&new_ini, b"another configuration");
            Err(PortError::Platform("injected commit failure".into()))
        })
        .unwrap_err();
    assert!(failure.to_string().contains("回滚未完成"));
    assert_eq!(fs::read(keep).unwrap(), b"foreign");
    assert_eq!(fs::read(new_ini).unwrap(), b"another configuration");
    assert!(f.source.join("php.exe").is_file() && f.source.join("php.ini").is_file());
}

#[test]
fn prevents_junction_escapes_under_the_version_and_in_the_destination_parent() {
    let f = Fixture::new();
    let outside = f.root.join("outside");
    write(&outside.join("sentinel"), b"safe");
    // NTFS junctions exercise the reparse checks without developer mode or elevation.
    let junction = |link: &Path| {
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = std::process::Command::new(powershell)
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "New-Item -ItemType Junction -Path $env:MENV_TEST_LINK -Target $env:MENV_TEST_TARGET -ErrorAction Stop"])
            .env("MENV_TEST_LINK", link)
            .env("MENV_TEST_TARGET", &outside)
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    let link = f.source.join("linked");
    junction(&link);
    assert!(f.inspect(false).is_err());
    assert!(f.inspect(true).is_err());
    fs::remove_dir(&link).unwrap();
    let external = f.external();
    let linked = external.join(r"ext\linked");
    junction(&linked);
    assert!(f
        .manual(&external, ManualPhpRemoval::DeleteDirectory)
        .is_err());
    fs::remove_dir(linked).unwrap();
    fs::create_dir_all(&f.store.client_dir).unwrap();
    let env = f.store.client_dir.join("env");
    junction(&env);
    assert!(f.inspect(true).is_err());
    fs::remove_dir(env).unwrap();
    assert_eq!(fs::read(outside.join("sentinel")).unwrap(), b"safe");
}

#[test]
fn migrates_to_a_separate_temporary_client_root() {
    let mut f = Fixture::new();
    let test_binary = std::env::current_exe().unwrap();
    let client = test_binary
        .parent()
        .unwrap()
        .join(f.root.file_name().unwrap());
    fs::create_dir(&client).unwrap();
    f.store.client_dir = client.clone();
    let dest = client.join(r"env\php\8.4.29");
    let content = vec![0xab; 163_845];
    write(&f.source.join(r"ext\large.dll"), &content);
    let change = f.inspect(true).unwrap();
    f.store.apply(&change, PLAN, &mut || Ok(())).unwrap();
    f.store.finish(&change, PLAN).unwrap();
    assert_eq!(fs::read(dest.join(r"ext\large.dll")).unwrap(), content);
    fs::remove_dir_all(client).unwrap();
}
