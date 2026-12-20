use crate::validate_local_windows_path;
use cxszn_menv_ports::PortError;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{ErrorKind, Read, Seek, Write};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows::core::HSTRING;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FileDispositionInfo, FileRenameInfo, GetDriveTypeW, SetFileInformationByHandle, DELETE,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_RENAME_INFO, FILE_SHARE_READ,
};

const MAX_TEMPLATE_BYTES: usize = 4 * 1024 * 1024;

/// Resolve the legacy mirror for reading, migration and existing recovery plans.
pub fn php_ini_path(data_root: &Path, executable: &Path) -> Result<PathBuf, PortError> {
    let root = local_path(data_root)?;
    let executable = local_path(executable)?;
    let target = PathBuf::from(root)
        .join("php-ini")
        .join(&executable[..1])
        .join(&executable[3..])
        .join("php.ini");
    ensure_no_reparse(&target, true)?;
    Ok(target)
}

/// Resolve the version's own php.ini without using PHP's global search paths.
pub fn version_ini_path(executable: &Path) -> Result<PathBuf, PortError> {
    let normalized = local_path(executable)?;
    let executable = Path::new(&normalized);
    if !executable
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("php.exe"))
        || !matches!(
            unsafe { GetDriveTypeW(&HSTRING::from(&normalized[..3])) },
            2 | 3 | 5 | 6
        )
    {
        return Err(PortError::InvalidPath(
            "expected php.exe on a local drive".into(),
        ));
    }
    ensure_no_reparse(executable, false)?;
    if !executable.is_file() {
        return Err(PortError::InvalidPath(
            "PHP executable must be a regular file".into(),
        ));
    }
    let target = executable.with_file_name("php.ini");
    ini_is_file(&target)?;
    Ok(target)
}

/// Read an adjacent distribution template without creating or reading php.ini.
pub fn version_ini_template(executable: &Path) -> Result<Option<(String, String)>, PortError> {
    let target = version_ini_path(executable)?;
    for name in ["php.ini-development", "php.ini-production"] {
        let template = target.with_file_name(name);
        if ini_is_file(&template)? {
            let ext = local_path(&target.with_file_name("ext"))?;
            let contents = initialize_ini_template(&template, &ext)?;
            return Ok(Some((local_path(&template)?, contents)));
        }
    }
    Ok(None)
}

pub(crate) fn initialize_ini_template(
    template: &Path,
    extension_dir: &str,
) -> Result<String, PortError> {
    let bytes = read_ini(template, MAX_TEMPLATE_BYTES as u64)?;
    let invalid =
        || PortError::InvalidPath("PHP 配置模板须为不超过 4 MiB 的有效 UTF-8 文本。".into());
    let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
    if text.contains('\0') {
        return Err(invalid());
    }

    let quoted_ext = format!(
        "\"{}\"",
        extension_dir.replace("\\$", "\\\\$").replace('$', "\\$")
    );
    let mut updated_len = text.len();
    let mut active = false;
    let mut ini = crate::php_files::rewrite_ini(text, |key, value| {
        if updated_len > MAX_TEMPLATE_BYTES || !key.eq_ignore_ascii_case("extension_dir") {
            return None;
        }
        updated_len = updated_len - value.unwrap_or_default().len() + quoted_ext.len();
        active = true;
        (updated_len <= MAX_TEMPLATE_BYTES).then(|| quoted_ext.clone())
    });
    if updated_len > MAX_TEMPLATE_BYTES {
        return Err(invalid());
    }
    if !active {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let position = if text.starts_with('\u{feff}') { 3 } else { 0 };
        ini.insert_str(position, &format!("extension_dir = {quoted_ext}{eol}"));
    }
    if ini.len() > MAX_TEMPLATE_BYTES {
        return Err(invalid());
    }
    Ok(ini)
}

pub fn effective_ini_path(
    data_root: &Path,
    executable: &Path,
    managed: bool,
) -> Result<PathBuf, PortError> {
    let target = version_ini_path(executable)?;
    if managed && !ini_is_file(&target)? {
        let legacy = php_ini_path(data_root, executable)?;
        if ini_is_file(&legacy)? {
            return Ok(legacy);
        }
    }
    Ok(target)
}

fn ini_is_file(path: &Path) -> Result<bool, PortError> {
    match fs::symlink_metadata(path) {
        Ok(metadata)
            if metadata.is_file()
                && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 =>
        {
            Ok(true)
        }
        Ok(_) => Err(PortError::InvalidPath(
            "php.ini must be a regular local file".into(),
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(PortError::Platform(format!("inspect php.ini: {error}"))),
    }
}

pub fn local_path(path: &Path) -> Result<String, PortError> {
    let normalized = validate_local_windows_path(path)?;
    if path.to_str().is_none_or(|raw| raw.trim() != raw)
        || normalized[3..]
            .split('\\')
            .any(|part| part.is_empty() || part.ends_with([' ', '.']) || part.contains([':', '\0']))
    {
        return Err(PortError::InvalidPath("invalid local PHP path".into()));
    }
    Ok(normalized)
}

// The UUID suffix can exceed MAX_PATH even when the final php.ini fits.
pub(crate) fn move_path(path: &Path) -> Result<HSTRING, PortError> {
    Ok(HSTRING::from(format!(r"\\?\{}", local_path(path)?)))
}

pub fn ensure_no_reparse(path: &Path, allow_missing: bool) -> Result<(), PortError> {
    for component in path.ancestors() {
        match std::fs::symlink_metadata(component) {
            Ok(metadata) if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 => {
                return Err(PortError::InvalidPath(
                    "PHP paths cannot contain symlinks or reparse points".into(),
                ));
            }
            Ok(_) => {}
            Err(error) if allow_missing && error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(PortError::Platform(format!("check PHP path: {error}"))),
        }
    }
    Ok(())
}

pub fn ini_hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub fn read_ini(path: &Path, limit: u64) -> Result<Vec<u8>, PortError> {
    let path = PathBuf::from(local_path(path)?);
    ensure_no_reparse(&path, false)?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&path)
        .map_err(|e| PortError::Platform(format!("open php.ini: {e}")))?;
    read_ini_file(&file, limit)
}

fn read_ini_file(file: &fs::File, limit: u64) -> Result<Vec<u8>, PortError> {
    let metadata = file
        .metadata()
        .map_err(|e| PortError::Platform(format!("inspect php.ini: {e}")))?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || metadata.len() > limit
    {
        return Err(PortError::InvalidPath(
            "php.ini must be a regular file within the size limit".into(),
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| PortError::Platform(format!("read php.ini: {e}")))?;
    if bytes.len() as u64 > limit {
        return Err(PortError::InvalidPath(
            "php.ini exceeds the size limit".into(),
        ));
    }
    Ok(bytes)
}

pub fn extension_files(directory: &Path) -> Result<Vec<String>, PortError> {
    let directory = PathBuf::from(local_path(directory)?);
    ensure_no_reparse(&directory, true)?;
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(PortError::Platform(format!("list PHP extensions: {e}"))),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| PortError::Platform(format!("list PHP extension: {e}")))?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let Some(module) = lower
            .strip_prefix("php_")
            .and_then(|s| s.strip_suffix(".dll"))
        else {
            continue;
        };
        if module.is_empty()
            || module.starts_with('.')
            || !module
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            continue;
        }
        let metadata = entry
            .metadata()
            .map_err(|e| PortError::Platform(format!("inspect PHP extension: {e}")))?;
        if metadata.is_file() && metadata.file_attributes() & 0x400 == 0 {
            names.push(name);
        }
    }
    names.sort_by_cached_key(|name| name.to_ascii_lowercase());
    Ok(names)
}

/// Reproduce the legacy mirror format for compatibility fixtures.
pub fn publish_ini(
    data_root: &Path,
    executable: &Path,
    plan_id: u128,
    expected: Option<&[u8]>,
    content: &[u8],
) -> Result<(), PortError> {
    let target = php_ini_path(data_root, executable)?;
    let parent = target
        .parent()
        .expect("computed PHP configuration directory");
    fs::create_dir_all(parent)
        .map_err(|e| PortError::Platform(format!("create PHP configuration directory: {e}")))?;
    publish_ini_file(&target, plan_id, expected, content)
}

pub fn publish_version_ini(
    executable: &Path,
    plan_id: u128,
    expected: Option<&[u8]>,
    content: &[u8],
) -> Result<(), PortError> {
    let target = version_ini_path(executable)?;
    publish_ini_file(&target, plan_id, expected, content)
}

/// Resolve the project's private ini target without creating the directory.
pub fn project_ini_path(project_root: &Path, run_directory: &str) -> Result<PathBuf, PortError> {
    let root = crate::php_server::normalized_docroot(project_root)?;
    let docroot = crate::site_project::resolve_docroot(&root, run_directory)?;
    if docroot == root {
        return Err(PortError::InvalidPath(
            "使用项目独立配置时，运行目录必须是项目的公开子目录。".into(),
        ));
    }
    let directory = root.join(".cxszn_menv");
    let target = directory.join("php.ini");
    match fs::symlink_metadata(&directory) {
        Ok(metadata)
            if metadata.is_dir()
                && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0 =>
        {
            ini_is_file(&target)?;
        }
        Ok(_) => return Err(PortError::InvalidPath("项目配置目录不是普通目录。".into())),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(PortError::Platform(format!("检查项目配置目录：{error}"))),
    }
    Ok(target)
}

pub fn publish_project_ini(
    project_root: &Path,
    run_directory: &str,
    plan_id: u128,
    expected: Option<&[u8]>,
    content: &[u8],
) -> Result<(), PortError> {
    let target = project_ini_path(project_root, run_directory)?;
    let directory = target.parent().expect("computed project ini directory");
    if expected.is_none()
        && !directory
            .try_exists()
            .map_err(|error| PortError::Platform(format!("检查项目配置目录：{error}")))?
    {
        ensure_no_reparse(directory.parent().expect("validated project root"), false)?;
        fs::create_dir(directory)
            .map_err(|error| PortError::Platform(format!("创建项目配置目录：{error}")))?;
    }
    publish_ini_file(&target, plan_id, expected, content)
}

/// Stage a complete sibling file. A fresh save fails if another writer created the target.
fn publish_ini_file(
    target: &Path,
    plan_id: u128,
    expected: Option<&[u8]>,
    content: &[u8],
) -> Result<(), PortError> {
    let parent = target
        .parent()
        .expect("validated PHP configuration directory");
    ensure_no_reparse(parent, false)?;
    let temp = parent.join(format!("{plan_id:032x}.php.ini.tmp"));
    let mut file = ini_rename_options()
        .access_mode((FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE).0)
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|e| PortError::Platform(format!("stage php.ini: {e}")))?;
    file.write_all(content)
        .and_then(|_| file.sync_all())
        .and_then(|_| file.rewind())
        .map_err(|_| ini_recovery(&temp))?;
    if read_ini_file(&file, content.len() as u64).map_err(|_| ini_recovery(&temp))? != content {
        return Err(ini_recovery(&temp));
    }
    let Some(expected) = expected else {
        return rename_ini_file(&file, target).map_err(|_| ini_recovery(&temp));
    };
    let original = ini_rename_options()
        .access_mode((FILE_GENERIC_READ | DELETE).0)
        .open(target)
        .map_err(|_| ini_recovery(&temp))?;
    if read_ini_file(&original, expected.len() as u64).map_err(|_| ini_recovery(&temp))? != expected
    {
        return Err(ini_recovery(&temp));
    }
    let held = parent.join(format!("{plan_id:032x}.php.ini.old"));
    rename_ini_file(&original, &held).map_err(|_| ini_recovery(&temp))?;
    #[cfg(test)]
    tests::before_replace();
    finish_ini_replacement(target, &file, &temp, &original, &held)
}

fn finish_ini_replacement(
    target: &Path,
    staged: &fs::File,
    temp: &Path,
    original: &fs::File,
    held: &Path,
) -> Result<(), PortError> {
    if rename_ini_file(staged, target).is_err() {
        // Keep any newly created php.ini. Restore the same old file only into a vacant name.
        return Err(if rename_ini_file(original, target).is_ok() {
            ini_recovery(temp)
        } else {
            ini_recovery(held)
        });
    }
    unsafe {
        SetFileInformationByHandle(
            HANDLE(original.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&FILE_DISPOSITION_INFO { DeleteFile: true }).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    }
    .map_err(|_| ini_recovery(held))
}

fn ini_recovery(path: &Path) -> PortError {
    PortError::IniRecoveryRequired {
        path: path.to_string_lossy().into_owned(),
    }
}

fn ini_rename_options() -> fs::OpenOptions {
    let mut options = fs::OpenOptions::new();
    options
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0);
    options
}

pub fn retire_legacy_ini(
    data_root: &Path,
    executable: &Path,
    plan_id: &str,
    expected: &[u8],
) -> Result<(), PortError> {
    if !crate::php_files::valid_id(plan_id) {
        return Err(PortError::InvalidPath(
            "configuration plan id must be a UUID".into(),
        ));
    }
    let source = php_ini_path(data_root, executable)?;
    let file = ini_rename_options()
        .access_mode((FILE_GENERIC_READ | DELETE).0)
        .open(&source)
        .map_err(|error| PortError::Platform(format!("open legacy php.ini: {error}")))?;
    if read_ini_file(&file, expected.len() as u64)? != expected {
        return Err(PortError::Platform("legacy php.ini changed".into()));
    }
    let archive = source.with_file_name(format!("php.ini.{plan_id}.bak"));
    rename_ini_file(&file, &archive)?;
    if read_ini(&archive, expected.len() as u64).as_deref() != Ok(expected) {
        return Err(ini_recovery(&archive));
    }
    Ok(())
}

pub(crate) fn rename_ini_file(file: &fs::File, destination: &Path) -> Result<(), PortError> {
    let parent = destination
        .parent()
        .expect("validated PHP configuration directory");
    ensure_no_reparse(parent, false)?;
    let absolute = move_path(destination)?;
    let wide_name: &[u16] = &absolute;
    let name_bytes = std::mem::size_of_val(wide_name);
    let name_offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let buffer_bytes = name_offset + name_bytes + size_of::<u16>();
    let mut storage = vec![0usize; buffer_bytes.div_ceil(size_of::<usize>())];
    let rename = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // Aligned storage includes the variable-length UTF-16 name and its trailing NUL.
    unsafe {
        rename.write(FILE_RENAME_INFO {
            FileNameLength: name_bytes as u32,
            ..FILE_RENAME_INFO::default()
        });
        std::ptr::copy_nonoverlapping(
            wide_name.as_ptr(),
            rename.cast::<u8>().add(name_offset).cast(),
            wide_name.len(),
        );
        // ReplaceIfExists stays false, so unrelated archives cannot be overwritten.
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileRenameInfo,
            rename.cast(),
            buffer_bytes as u32,
        )
    }
    .map_err(|error| PortError::Platform(format!("rename php.ini: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static BEFORE_REPLACE: Cell<Option<Box<dyn FnOnce()>>> = Cell::new(None);
    }

    pub(super) fn before_replace() {
        BEFORE_REPLACE.with(|hook| {
            if let Some(run) = hook.take() {
                run();
            }
        });
    }

    struct InstallFixture(PathBuf);

    impl InstallFixture {
        fn new(label: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("menv-ini-{label}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn executable(&self) -> PathBuf {
            let path = self.0.join("php.exe");
            fs::write(&path, b"PHP fixture").unwrap();
            path
        }
    }

    impl Drop for InstallFixture {
        fn drop(&mut self) {
            assert_eq!(self.0.parent(), Some(std::env::temp_dir().as_path()));
            assert!(self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("menv-ini-"));
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn resolves_same_directory_ini_before_managed_legacy_and_ignores_manual_legacy() {
        let fixture = InstallFixture::new("resolve");
        let exe = fixture.executable();
        let data = fixture.0.join("data");
        let local = fixture.0.join("php.ini");
        let legacy = php_ini_path(&data, &exe).unwrap();
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, b"legacy configuration").unwrap();

        assert_eq!(effective_ini_path(&data, &exe, true).unwrap(), legacy);
        assert_eq!(effective_ini_path(&data, &exe, false).unwrap(), local);
        assert!(!local.exists());
        fs::write(&local, b"version configuration").unwrap();
        assert_eq!(effective_ini_path(&data, &exe, true).unwrap(), local);
        assert_eq!(effective_ini_path(&data, &exe, false).unwrap(), local);
    }

    #[test]
    fn initializes_the_preferred_version_template_without_writing_php_ini() {
        let fixture = InstallFixture::new("template");
        let exe = fixture.executable();
        let development = exe.with_file_name("php.ini-development");
        let production = exe.with_file_name("php.ini-production");
        let ext = fixture.0.join("ext");

        assert_eq!(version_ini_template(&exe).unwrap(), None);
        let original = "\u{feff}[PHP]\r\n; extension_dir = \"ext\"\r\n";
        fs::write(&production, original).unwrap();
        assert_eq!(
            version_ini_template(&exe).unwrap(),
            Some((
                production.to_str().unwrap().to_owned(),
                format!(
                    "\u{feff}extension_dir = \"{}\"\r\n{}",
                    ext.display(),
                    &original[3..]
                ),
            ))
        );

        let original = "[PHP]\nExtension_Dir = ext\nmemory_limit = 128M\n";
        fs::write(&development, original).unwrap();
        assert_eq!(
            version_ini_template(&exe).unwrap(),
            Some((
                development.to_str().unwrap().to_owned(),
                format!(
                    "[PHP]\nExtension_Dir = \"{}\"\nmemory_limit = 128M\n",
                    ext.display()
                ),
            ))
        );
        assert_eq!(fs::read_to_string(development).unwrap(), original);
        assert!(!exe.with_file_name("php.ini").exists());
    }

    #[test]
    fn refuses_invalid_version_templates_without_falling_back() {
        let fixture = InstallFixture::new("invalid-template");
        let exe = fixture.executable();
        let development = exe.with_file_name("php.ini-development");
        fs::write(exe.with_file_name("php.ini-production"), b"[PHP]\n").unwrap();

        fs::write(&development, [0xff]).unwrap();
        assert!(version_ini_template(&exe).is_err());
        fs::write(&development, vec![b' '; MAX_TEMPLATE_BYTES + 1]).unwrap();
        assert!(version_ini_template(&exe).is_err());
        fs::write(&development, vec![b' '; MAX_TEMPLATE_BYTES]).unwrap();
        assert!(version_ini_template(&exe).is_err());
        fs::write(&development, "[PHP]\n").unwrap();
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&development)
            .unwrap();
        assert!(version_ini_template(&exe).is_err());
        drop(held);
        fs::remove_file(&development).unwrap();
        fs::create_dir(&development).unwrap();
        assert!(version_ini_template(&exe).is_err());
        assert!(version_ini_template(Path::new(r"\\server\share\php.exe")).is_err());
    }

    #[test]
    fn creates_and_edits_only_the_fixed_project_ini_after_publication() {
        let fixture = InstallFixture::new("project");
        let root = &fixture.0;
        fs::create_dir(root.join("public")).unwrap();
        let directory = root.join(".cxszn_menv");
        let target = directory.join("php.ini");
        assert_eq!(project_ini_path(root, "public").unwrap(), target);
        assert!(!directory.exists());

        publish_project_ini(root, "public", 1, None, b"initial").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"initial");
        assert!(publish_project_ini(root, "public", 2, None, b"unapproved").is_err());
        assert!(publish_project_ini(root, "public", 3, Some(b"stale"), b"edit").is_err());
        assert_eq!(fs::read(&target).unwrap(), b"initial");
        publish_project_ini(root, "public", 4, Some(b"initial"), b"edit").unwrap();
        assert_eq!(fs::read(target).unwrap(), b"edit");
    }

    #[test]
    fn project_ini_rejects_exposed_roots_and_traversal_without_creating_a_directory() {
        let fixture = InstallFixture::new("unsafe-project");
        let root = &fixture.0;
        fs::create_dir(root.join("public")).unwrap();
        for run_directory in [".", "..\\outside", r"C:\public", ".cxszn_menv"] {
            assert!(project_ini_path(root, run_directory).is_err());
            assert!(publish_project_ini(root, run_directory, 1, None, b"initial").is_err());
        }
        let directory = root.join(".cxszn_menv");
        assert!(!directory.exists());
        fs::write(directory, b"preexisting file").unwrap();
        assert!(project_ini_path(root, "public").is_err());
    }

    #[test]
    fn publishes_locally_without_overwriting_unapproved_configuration() {
        let fixture = InstallFixture::new("publish");
        let missing_dir = fixture.0.join("missing");
        assert!(publish_version_ini(&missing_dir.join("php.exe"), 1, None, b"new").is_err());
        assert!(!missing_dir.exists());

        let exe = fixture.executable();
        let wrong_exe = fixture.0.join("other.exe");
        fs::write(&wrong_exe, []).unwrap();
        assert!(version_ini_path(&wrong_exe).is_err());
        let local = version_ini_path(&exe).unwrap();
        assert_eq!(local, exe.with_file_name("php.ini"));
        publish_version_ini(&exe, 2, None, b"initial").unwrap();
        assert!(publish_version_ini(&exe, 3, None, b"outside creation").is_err());
        assert!(publish_version_ini(&exe, 4, Some(b"stale"), b"stale edit").is_err());
        assert_eq!(fs::read(&local).unwrap(), b"initial");
        publish_version_ini(&exe, 5, Some(b"initial"), b"approved edit").unwrap();
        assert_eq!(fs::read(&local).unwrap(), b"approved edit");
    }

    #[test]
    fn publishing_does_not_rename_the_target_while_a_writer_has_it_open() {
        let fixture = InstallFixture::new("writer");
        let exe = fixture.executable();
        let target = exe.with_file_name("php.ini");
        fs::write(&target, b"approved original").unwrap();
        let mut writer = fs::OpenOptions::new().write(true).open(&target).unwrap();

        let result = publish_version_ini(&exe, 1, Some(b"approved original"), b"planned edit");
        assert!(
            result.is_err(),
            "publishing must fail while the target can still be edited"
        );
        writer.write_all(b"competing writer!").unwrap();
        drop(writer);
        assert_eq!(fs::read(target).unwrap(), b"competing writer!");
    }

    #[test]
    fn publishing_does_not_discard_a_competing_edit_after_readback() {
        let fixture = InstallFixture::new("race");
        let exe = fixture.executable();
        let target = exe.with_file_name("php.ini");
        fs::write(&target, b"approved original").unwrap();
        let destination = target.clone();
        BEFORE_REPLACE.set(Some(Box::new(move || {
            fs::write(destination, b"competing edit").unwrap();
        })));

        let result = publish_version_ini(&exe, 1, Some(b"approved original"), b"planned edit");
        let held = fixture.0.join(format!("{:032x}.php.ini.old", 1));
        let staged = fixture.0.join(format!("{:032x}.php.ini.tmp", 1));
        assert_eq!(result, Err(ini_recovery(&held)));
        assert_eq!(fs::read(target).unwrap(), b"competing edit");
        assert_eq!(fs::read(held).unwrap(), b"approved original");
        assert_eq!(fs::read(staged).unwrap(), b"planned edit");
    }

    #[test]
    fn publishing_does_not_change_an_external_hard_link_to_the_original() {
        let fixture = InstallFixture::new("hardlink");
        let exe = fixture.executable();
        let target = exe.with_file_name("php.ini");
        let alias = fixture.0.join("external.ini");
        fs::write(&target, b"approved original").unwrap();
        fs::hard_link(&target, &alias).unwrap();

        publish_version_ini(&exe, 1, Some(b"approved original"), b"planned edit").unwrap();
        assert_eq!(fs::read(target).unwrap(), b"planned edit");
        assert_eq!(fs::read(alias).unwrap(), b"approved original");
        assert!(!fixture.0.join(format!("{:032x}.php.ini.old", 1)).exists());
    }

    #[test]
    fn failed_publication_restores_the_original_handle_into_a_vacant_target() {
        let fixture = InstallFixture::new("restore");
        let target = fixture.executable().with_file_name("php.ini");
        let held = fixture.0.join(format!("{:032x}.php.ini.old", 1));
        let temp = fixture.0.join(format!("{:032x}.php.ini.tmp", 1));
        fs::write(&target, b"approved original").unwrap();
        fs::write(&temp, b"planned edit").unwrap();
        let original = ini_rename_options()
            .access_mode((FILE_GENERIC_READ | DELETE).0)
            .open(&target)
            .unwrap();
        // This handle omits DELETE access so Windows will refuse the stage rename.
        let staged = fs::File::open(&temp).unwrap();
        rename_ini_file(&original, &held).unwrap();

        assert_eq!(
            finish_ini_replacement(&target, &staged, &temp, &original, &held),
            Err(ini_recovery(&temp))
        );
        assert_eq!(fs::read(target).unwrap(), b"approved original");
        assert!(!held.exists());
        assert_eq!(fs::read(temp).unwrap(), b"planned edit");
    }

    #[test]
    fn rejects_version_paths_through_a_junction() {
        let fixture = InstallFixture::new("junction");
        let version = fixture.0.join("version");
        fs::create_dir(&version).unwrap();
        fs::write(version.join("php.exe"), b"PHP fixture").unwrap();
        let local = version.join("php.ini");
        fs::write(&local, b"original").unwrap();
        let link = fixture.0.join("redirected");
        create_junction(&link, &version);
        let redirected = link.join("php.exe");
        assert!(matches!(
            version_ini_path(&redirected),
            Err(PortError::InvalidPath(_))
        ));
        assert!(version_ini_template(&redirected).is_err());
        assert!(
            publish_version_ini(&redirected, 1, Some(b"original"), b"redirected write").is_err()
        );
        assert_eq!(fs::read(local).unwrap(), b"original");
        fs::remove_dir(link).unwrap();
    }

    #[test]
    fn rejects_a_project_ini_directory_redirected_through_a_junction() {
        let fixture = InstallFixture::new("project-junction");
        let root = fixture.0.join("project");
        fs::create_dir_all(root.join("public")).unwrap();
        let outside = fixture.0.join("outside");
        fs::create_dir(&outside).unwrap();
        let ini = outside.join("php.ini");
        fs::write(&ini, b"original").unwrap();
        let link = root.join(".cxszn_menv");
        create_junction(&link, &outside);

        assert!(project_ini_path(&root, "public").is_err());
        assert!(publish_project_ini(&root, "public", 1, Some(b"original"), b"edit").is_err());
        assert_eq!(fs::read(ini).unwrap(), b"original");
        fs::remove_dir(link).unwrap();
    }

    fn create_junction(link: &Path, target: &Path) {
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let output = std::process::Command::new(powershell)
            .args(["-NoProfile", "-NonInteractive", "-Command",
                "New-Item -ItemType Junction -Path $env:MENV_TEST_LINK -Target $env:MENV_TEST_TARGET -ErrorAction Stop"])
            .env("MENV_TEST_LINK", link)
            .env("MENV_TEST_TARGET", target)
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn legacy_retirement_keeps_bytes_and_never_overwrites_an_existing_archive() {
        let fixture = InstallFixture::new("archive");
        let exe = fixture.executable();
        let data = fixture.0.join("data");
        let legacy = php_ini_path(&data, &exe).unwrap();
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, b"legacy").unwrap();
        let id = "12345678-abcd-1234-abcd-123456789012";
        let archive = legacy.with_file_name(format!("php.ini.{id}.bak"));
        assert!(retire_legacy_ini(&data, &exe, id, b"stale").is_err());
        assert!(retire_legacy_ini(&data, &exe, "../forbidden", b"legacy").is_err());
        assert!(!archive.exists());
        fs::write(&archive, b"foreign archive").unwrap();
        assert!(retire_legacy_ini(&data, &exe, id, b"legacy").is_err());
        assert_eq!(fs::read(&archive).unwrap(), b"foreign archive");
        assert_eq!(fs::read(&legacy).unwrap(), b"legacy");

        let id = "12345678-abcd-1234-abcd-123456789013";
        retire_legacy_ini(&data, &exe, id, b"legacy").unwrap();
        assert!(!legacy.exists());
        assert_eq!(
            fs::read(legacy.with_file_name(format!("php.ini.{id}.bak"))).unwrap(),
            b"legacy"
        );
    }

    #[test]
    fn publish_works_when_sibling_temporary_path_exceeds_max_path() {
        let root = std::env::temp_dir().join(format!("menv-long-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let executable = PathBuf::from(r"R:\Apps")
            .join("v".repeat(184))
            .join("php.exe");
        let target = php_ini_path(&root, &executable).unwrap();
        assert!(
            target
                .parent()
                .unwrap()
                .join(format!("{:032x}.php.ini.tmp", 1))
                .as_os_str()
                .len()
                > 260
        );
        let result = publish_ini(&root, &executable, 1, None, b"memory_limit=256M");
        fs::remove_dir_all(&root).unwrap();
        result.unwrap();
    }

    #[test]
    fn mirrors_local_executable_below_data_root_without_creating_files() {
        let root = std::env::temp_dir().join(format!("menv-ini-path-{}", std::process::id()));
        let target = php_ini_path(&root, Path::new(r"C:\Apps\PHP 8.3\php83.exe")).unwrap();
        assert_eq!(
            target,
            root.join(r"php-ini\C\Apps\PHP 8.3\php83.exe\php.ini")
        );
        assert!(!root.exists());
        for path in [
            r"\\server\share\php.exe",
            r"C:\..\php.exe",
            r"C:\D:\php.exe",
            r"C:\\Windows\php.exe",
            r"C:\directory. \php.exe",
            r"C:\php.exe:stream",
        ] {
            assert!(php_ini_path(&root, Path::new(path)).is_err(), "{path}");
        }
    }
}
