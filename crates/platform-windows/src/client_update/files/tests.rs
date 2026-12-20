use super::*;
use crate::php_ini::ini_hash;
use std::io::Write;

const VERSION: &str = "1.2.3";

#[test]
fn nsis_uses_the_interactive_upgrade_path_without_prior_uninstall() {
    let path = Path::new(r"C:\MEnv Test\cxszn_menv_1.2.3_x64-setup.exe");
    let cmd = installer_command(path);
    assert_eq!(cmd.get_program(), path);
    assert_eq!(cmd.get_current_dir(), path.parent());
    assert_eq!(cmd.get_args().collect::<Vec<_>>(), ["/UPDATE"]);
}

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv-update-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn setup() -> Vec<u8> {
    let mut bytes = vec![0; 128];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60] = 64;
    bytes[64..70].copy_from_slice(b"PE\0\0\x4c\x01");
    bytes[86] = 2;
    bytes[88..90].copy_from_slice(&0x10bu16.to_le_bytes());
    bytes
}

fn archive(entry: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(entry, zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"test").unwrap();
    zip.finish().unwrap().into_inner()
}

fn asset(bytes: &[u8], installer: bool) -> Asset {
    Asset {
        file_name: file_name(VERSION, installer),
        size_bytes: bytes.len() as u64,
        sha256: ini_hash(bytes),
    }
}

#[test]
fn installation_marker_only_matches_the_running_desktop_in_that_installation() {
    let f = Fixture::new();
    let exe = f.0.join("MEnv.exe");
    let other = f.0.join("other");
    fs::create_dir(&other).unwrap();
    fs::write(&exe, setup()).unwrap();
    assert!(!installation_matches(&exe, &f.0));
    fs::write(f.0.join("uninstall.exe"), setup()).unwrap();
    fs::write(other.join("MEnv.exe"), setup()).unwrap();
    assert!(installation_matches(&exe, &f.0));
    assert!(!installation_matches(&exe, &other));
    assert!(!installation_matches(&other.join("MEnv.exe"), &f.0));
    assert!(!installation_matches(&f.0.join("uninstall.exe"), &f.0));
}

#[test]
fn x86_nsis_is_published_once_and_never_overwrites_a_conflict() {
    let f = Fixture::new();
    let root = f.0.join("data");
    let bytes = setup();
    let asset = asset(&bytes, true);
    let target = destination(&root, VERSION, &asset).unwrap();
    assert!(lock_parents(&target, false).unwrap().is_none());
    assert_eq!(cached(&root, VERSION, &asset).unwrap(), None);
    assert!(!root.exists());
    let path = save(&root, VERSION, &asset, &bytes).unwrap();
    assert_eq!(
        path,
        root.join(r"updates\1.2.3\cxszn_menv_1.2.3_x64-setup.exe")
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    let (verified, locks) = prepare_open(&root, VERSION, &asset, false).unwrap();
    assert_eq!(verified, path);
    assert!(fs::rename(path.parent().unwrap(), root.join("moved")).is_err());
    assert!(fs::write(&path, b"change").is_err());
    assert!(fs::rename(&path, root.join("renamed")).is_err());
    assert_eq!(save(&root, VERSION, &asset, &bytes).unwrap(), path);
    assert_eq!(cached(&root, VERSION, &asset).unwrap().unwrap(), path);
    drop(locks);
    fs::write(&path, vec![0; bytes.len()]).unwrap();
    assert!(save(&root, VERSION, &asset, &bytes).is_err());
    assert!(cached(&root, VERSION, &asset).is_err());
    assert!(prepare_open(&root, VERSION, &asset, true).is_err());
    assert_eq!(fs::read(&path).unwrap(), vec![0; bytes.len()]);
}

#[test]
fn invalid_content_and_paths_do_not_publish_any_files() {
    let f = Fixture::new();
    let bytes = setup();
    let mut expected = asset(&bytes, true);
    assert!(save(&f.0, VERSION, &expected, &bytes[1..]).is_err());
    assert!(save(&f.0, VERSION, &expected, &vec![0; bytes.len()]).is_err());
    assert!(save(&f.0, VERSION, &asset(b"not PE", true), b"not PE").is_err());
    let mut dll = setup();
    dll[87] = 0x20;
    assert!(save(&f.0, VERSION, &asset(&dll, true), &dll).is_err());
    assert!(save(&f.0, r"..\outside", &expected, &bytes).is_err());
    assert!(save(Path::new(r"\\host\share"), VERSION, &expected, &bytes).is_err());
    expected.file_name = r"..\wrong.exe".into();
    assert!(save(&f.0, VERSION, &expected, &bytes).is_err());
    for name in ["MEnv.exe", "cxszn_menv-1.2.3-windows-x64/../MEnv.exe"] {
        let zip = archive(name);
        assert!(save(&f.0, VERSION, &asset(&zip, false), &zip).is_err());
    }
    assert_eq!(fs::read_dir(&f.0).unwrap().count(), 0);
}

#[test]
fn zip_stays_archived_and_only_a_verified_copy_can_be_used() {
    let f = Fixture::new();
    let zip = archive("cxszn_menv-1.2.3-windows-x64/MEnv.exe");
    let asset = asset(&zip, false);
    let path = save(&f.0, VERSION, &asset, &zip).unwrap();
    assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    assert_eq!(cached(&f.0, VERSION, &asset).unwrap().unwrap(), path);
    assert_eq!(prepare_open(&f.0, VERSION, &asset, false).unwrap().0, path);
    assert!(prepare_open(&f.0, VERSION, &asset, true).is_err());
    let outside = f.0.join("outside.zip");
    fs::hard_link(&path, &outside).unwrap();
    assert!(cached(&f.0, VERSION, &asset).is_err());
    fs::remove_file(outside).unwrap();
    fs::write(&path, b"replaced").unwrap();
    assert!(prepare_open(&f.0, VERSION, &asset, false).is_err());
}

#[test]
fn junction_cannot_redirect_downloads_outside_the_data_root() {
    let f = Fixture::new();
    let outside = f.0.join("other");
    fs::create_dir(&outside).unwrap();
    let link = f.0.join("updates");
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let result = std::process::Command::new(powershell)
        .args([
            "-NoProfile", "-NonInteractive", "-Command",
            "New-Item -ItemType Junction -Path $env:MENV_TEST_LINK -Target $env:MENV_TEST_TARGET -ErrorAction Stop",
        ])
        .env("MENV_TEST_LINK", &link)
        .env("MENV_TEST_TARGET", &outside)
        .output()
        .unwrap();
    assert!(result.status.success());
    let bytes = setup();
    let asset = asset(&bytes, true);
    assert!(save(&f.0, VERSION, &asset, &bytes).is_err());
    assert!(cached(&f.0, VERSION, &asset).is_err());
    assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    fs::remove_dir(link).unwrap();
}
