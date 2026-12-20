//! Filesystem effects run under the native operation mutex. Only committed plans
//! may finish deleting their own quarantined originals.
use crate::php_ini::move_path;
use crate::php_ini::{ensure_no_reparse, local_path, php_ini_path, read_ini, version_ini_path};
use cxszn_menv_domain::{ManualPhpRemoval, PhpFileChange, PhpThreadSafety};
use cxszn_menv_ports::{PhpFileStore, PortError};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Seek};
use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FileDispositionInfo, GetBinaryTypeW, GetDriveTypeW, GetFileInformationByHandle, MoveFileExW,
    SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_READONLY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    MOVEFILE_WRITE_THROUGH,
};

pub struct WindowsPhpFileStore {
    pub client_dir: PathBuf,
    pub data_root: PathBuf,
}

fn invalid() -> PortError {
    PortError::InvalidPath("无法核对 PHP 文件归属，或目录已改变".into())
}

fn not_dedicated() -> PortError {
    PortError::InvalidPath("无法确认这是独立的 PHP 版本目录。请仅移除登记。".into())
}

fn io_error(error: io::Error) -> PortError {
    PortError::Platform(format!("无法操作 PHP 文件，请检查文件占用和权限。{error}"))
}

pub(crate) fn exists(path: &Path) -> Result<bool, PortError> {
    ensure_no_reparse(path, true)?;
    path.try_exists().map_err(io_error)
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

// The current php.ini travels with its version directory. Only an old plan
// can have another configuration path in its quarantine list.
fn legacy_ini(change: &PhpFileChange) -> Option<&String> {
    change
        .ini_path
        .as_ref()
        .filter(|ini| Path::new(ini) != Path::new(&change.install_directory).join("php.ini"))
}

fn paths(change: &PhpFileChange) -> impl Iterator<Item = &Path> {
    std::iter::once(&change.install_directory)
        .filter(|_| change.manual_removal != Some(ManualPhpRemoval::Unregister))
        .chain(legacy_ini(change))
        .chain(&change.backup_paths)
        .chain(&change.journal_path)
        .map(Path::new)
}

pub(crate) fn sibling(path: &Path, plan: &str, suffix: &str) -> PathBuf {
    let name = path.file_name().unwrap().to_string_lossy();
    path.with_file_name(format!(".{name}.{plan}.{suffix}"))
}

/// Resolve only the quarantined installation, without trusting a replacement at its old path.
pub fn retired_install_directory(
    change: &PhpFileChange,
    plan: &str,
) -> Result<Option<PathBuf>, PortError> {
    if change.manual_removal == Some(ManualPhpRemoval::Unregister) {
        return Ok(None);
    }
    let source = Path::new(&change.install_directory);
    if !valid_id(plan) || source.file_name().is_none() {
        return Err(invalid());
    }
    local_path(source)?;
    Ok(Some(sibling(source, plan, "retired")))
}

pub(crate) fn move_new(from: &Path, to: &Path) -> Result<(), PortError> {
    ensure_no_reparse(from, false)?;
    ensure_no_reparse(to, true)?;
    // Neither publication nor rollback may overwrite a file created by another process.
    unsafe { MoveFileExW(&move_path(from)?, &move_path(to)?, MOVEFILE_WRITE_THROUGH) }.map_err(
        |e| PortError::Platform(format!("无法移动 PHP 文件，请检查文件占用和目标冲突。{e}")),
    )
}

fn children(path: &Path) -> Result<Vec<PathBuf>, PortError> {
    let mut entries = fs::read_dir(path)
        .map_err(io_error)?
        .map(|entry| entry.map(|item| item.path()))
        .collect::<io::Result<Vec<_>>>()
        .map_err(io_error)?;
    entries.sort();
    Ok(entries)
}

#[derive(Clone, Copy)]
pub(crate) enum Access {
    Inspect,
    Manual,
    Exclusive,
}

pub(crate) fn open_entry(path: &Path, access: Access) -> Result<(File, String), PortError> {
    local_path(path)?;
    let mut options = OpenOptions::new();
    match access {
        // Running PHP images and their DLLs have to remain readable until confirmation.
        Access::Inspect | Access::Manual => options.access_mode(FILE_READ_ATTRIBUTES.0),
        Access::Exclusive => options
            .access_mode(FILE_READ_ATTRIBUTES.0 | DELETE.0)
            .share_mode(0),
    };
    let file = options
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(io_error)?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(|e| PortError::Platform(format!("无法核对 PHP 文件标识。{e}")))?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(invalid());
    }
    let directory = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    if matches!(access, Access::Manual) && !directory && info.nNumberOfLinks != 1 {
        return Err(not_dedicated());
    }
    if !directory && info.dwFileAttributes & FILE_ATTRIBUTE_READONLY.0 != 0 {
        return Err(PortError::Platform(
            "PHP 目录中有只读文件，请检查权限后重试。".into(),
        ));
    }
    let id = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    let time = ((info.ftLastWriteTime.dwHighDateTime as u64) << 32)
        | info.ftLastWriteTime.dwLowDateTime as u64;
    let size = ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64;
    let kind = if directory { 'd' } else { 'f' };
    let stamp = format!(
        "{kind}{:x}.{id:x}.{time:x}.{size:x}",
        info.dwVolumeSerialNumber
    );
    Ok((file, stamp))
}

fn inventory(path: &Path, access: Access) -> Result<Vec<(PathBuf, String)>, PortError> {
    ensure_no_reparse(path, false)?;
    let mut pending = vec![path.to_owned()];
    let mut entries = Vec::new();
    while let Some(item) = pending.pop() {
        let (_, stamp) = open_entry(&item, access)?;
        if stamp.starts_with('d') {
            pending.extend(children(&item)?);
        }
        entries.push((item, stamp));
    }
    Ok(entries)
}

// File IDs survive a sibling rename. Include every descendant so a newly added
// file invalidates approval, even if php.exe itself has not changed.
fn identity(path: &Path) -> Result<String, PortError> {
    entry_identity(path, Access::Exclusive)
}

pub(crate) fn entry_identity(path: &Path, access: Access) -> Result<String, PortError> {
    let entries = inventory(path, access)?;
    if matches!(access, Access::Manual) {
        check_distribution(path, &entries)?;
    }
    Ok(entries
        .into_iter()
        .map(|(_, stamp)| stamp)
        .collect::<Vec<_>>()
        .join(","))
}

fn manual_version(source: &Path) -> Result<(String, PhpThreadSafety), PortError> {
    let name = source
        .file_name()
        .ok_or_else(not_dedicated)?
        .to_string_lossy()
        .to_ascii_lowercase();
    let compiler =
        |value: &str| matches!(value, "vc11" | "vc14" | "vc15" | "vs16" | "vs17" | "vs18");
    let parts = name.split('-').collect::<Vec<_>>();
    let (version, safety) = match parts.as_slice() {
        ["php", version, "nts", "win32", build, "x64"] if compiler(build) => {
            (*version, PhpThreadSafety::Nts)
        }
        ["php", version, "win32", build, "x64"] if compiler(build) => {
            (*version, PhpThreadSafety::Ts)
        }
        ["php", version] => (*version, PhpThreadSafety::Unknown),
        [single] if single.starts_with("php") => (&single[3..], PhpThreadSafety::Unknown),
        [version]
            if source
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|p| p.eq_ignore_ascii_case("php")) =>
        {
            (*version, PhpThreadSafety::Unknown)
        }
        _ => return Err(not_dedicated()),
    };
    if !crate::catalog::is_full_php_version(version) {
        return Err(not_dedicated());
    }
    Ok((version.to_owned(), safety))
}

// Registration can outlive an installation. Recheck the distribution without executing it.
fn check_distribution(source: &Path, entries: &[(PathBuf, String)]) -> Result<(), PortError> {
    let (version, safety) = manual_version(source)?;
    let major = version.split('.').next().unwrap();
    let dll = format!("php{major}.dll");
    let ts = format!("php{major}ts.dll");
    let mut runtime = false;
    let mut template = false;
    let mut executable = false;
    for (item, stamp) in entries.iter().skip(1) {
        let name = item
            .file_name()
            .unwrap()
            .to_string_lossy()
            .to_ascii_lowercase();
        let top = item.parent() == Some(source);
        if stamp.starts_with('d') {
            if top
                && !matches!(
                    name.as_str(),
                    "dev" | "ext" | "extras" | "lib" | "sasl2" | "ssl" | "conf.d" | "logs" | "pear"
                )
            {
                return Err(not_dedicated());
            }
        } else if name.ends_with(".exe") {
            if !top
                || !matches!(
                    name.as_str(),
                    "php.exe" | "php-cgi.exe" | "php-win.exe" | "phpdbg.exe" | "deplister.exe"
                )
            {
                return Err(not_dedicated());
            }
            if name == "php.exe" {
                let mut binary = 0;
                unsafe { GetBinaryTypeW(&move_path(item)?, &mut binary) }
                    .map_err(|_| not_dedicated())?;
                // SCS_32BIT_BINARY / SCS_64BIT_BINARY
                if executable || !matches!(binary, 0 | 6) {
                    return Err(not_dedicated());
                }
                executable = true;
            }
        } else if top {
            if name == dll || name == ts {
                if runtime
                    || (name == dll && safety == PhpThreadSafety::Ts)
                    || (name == ts && safety == PhpThreadSafety::Nts)
                {
                    return Err(not_dedicated());
                }
                runtime = true;
            }
            template |= matches!(name.as_str(), "php.ini-production" | "php.ini-development");
            if !matches!(
                name.as_str(),
                "php.ini"
                    | "php.ini-development"
                    | "php.ini-production"
                    | "news"
                    | "news.txt"
                    | "license.txt"
                    | "snapshot.txt"
                    | "phar.phar.bat"
                    | "pharcommand.phar"
            ) && !name.starts_with("readme")
                && ![".dll", ".pdb", ".lib", ".pem", ".crt", ".ini.bak"]
                    .iter()
                    .any(|ext| name.ends_with(ext))
            {
                return Err(not_dedicated());
            }
        }
    }
    if !executable || !runtime || !template {
        return Err(not_dedicated());
    }
    Ok(())
}

fn source_access(change: &PhpFileChange, path: &Path) -> Access {
    if change.processes.is_some() && path == Path::new(&change.install_directory) {
        if change.manual_removal == Some(ManualPhpRemoval::DeleteDirectory) {
            return Access::Manual;
        }
        return Access::Inspect;
    }
    Access::Exclusive
}

pub(crate) fn journal_owned(path: &Path, source: &Path, version: &str) -> Result<bool, PortError> {
    if !exists(path)? || !path.is_file() {
        return Ok(false);
    }
    let prefix = format!("php-{version}-");
    let mut complete = false;
    let file = File::open(path).map_err(io_error)?;
    let reader = io::BufReader::new(file);
    for line in io::BufRead::split(reader, b'\n') {
        let Ok(entry) = serde_json::from_slice::<serde_json::Value>(&line.map_err(io_error)?)
        else {
            return Ok(false);
        };
        complete = matches!(entry["stage"].as_str(), Some("published" | "registered"));
        let valid = entry["schemaVersion"] == "1"
            && entry["updatedAtEpochSeconds"].is_u64()
            && entry["expectedSha256"]
                .as_str()
                .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && entry["fileName"].as_str().is_some_and(|s| {
                s.starts_with(&prefix) && s.ends_with(".zip") && !s.contains(['/', '\\', ':'])
            })
            && entry["managedDirectory"].as_str().is_some_and(|s| {
                s.replace('/', "\\")
                    .eq_ignore_ascii_case(&source.to_string_lossy())
            })
            && matches!(
                entry["stage"].as_str(),
                Some(
                    "planned"
                        | "staged"
                        | "downloading"
                        | "verifying"
                        | "published"
                        | "registered"
                        | "failed"
                )
            );
        if !valid {
            return Ok(false);
        }
    }
    Ok(complete)
}

impl WindowsPhpFileStore {
    fn manual_layout(&self, source: &Path) -> Result<String, PortError> {
        let normalized = local_path(source)?;
        let (version, _) = manual_version(source)?;
        let parent = source.parent().ok_or_else(not_dedicated)?;
        let drive = windows::core::HSTRING::from(&normalized[..3]);
        if parent.file_name().is_none() || !matches!(unsafe { GetDriveTypeW(&drive) }, 2 | 3 | 6) {
            return Err(not_dedicated());
        }
        let directory = PathBuf::from(normalized.to_lowercase());
        let system = [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramData",
        ]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from);
        for root in [self.client_dir.clone(), self.data_root.clone()]
            .into_iter()
            .chain(system)
        {
            let root = PathBuf::from(local_path(&root)?.to_lowercase());
            if directory.starts_with(&root) || root.starts_with(&directory) {
                return Err(not_dedicated());
            }
        }
        // On a cleanup retry the original directory can be absent or already reinstalled.
        if exists(parent)? {
            let resolved = parent.canonicalize().map_err(io_error)?;
            if !resolved
                .as_os_str()
                .eq_ignore_ascii_case(move_path(parent)?.to_string_lossy())
            {
                return Err(not_dedicated());
            }
        }
        Ok(version)
    }

    pub(crate) fn layout(
        &self,
        version: &str,
        source: &Path,
        migrate: bool,
    ) -> Result<Option<PathBuf>, PortError> {
        if !crate::catalog::is_full_php_version(version) {
            return Err(invalid());
        }
        let old = self
            .data_root
            .join(r"versions\php")
            .join(version)
            .join("x86_64");
        let new = self.client_dir.join(r"env\php").join(version);
        let source = local_path(source)?;
        let legacy = local_path(&old)?.eq_ignore_ascii_case(&source);
        if !legacy && (migrate || !local_path(&new)?.eq_ignore_ascii_case(&source)) {
            return Err(invalid());
        }
        if migrate {
            let old = PathBuf::from(local_path(&old)?.to_ascii_lowercase());
            let new = PathBuf::from(local_path(&new)?.to_ascii_lowercase());
            if new.starts_with(&old) || old.starts_with(&new) {
                return Err(invalid());
            }
        }
        Ok(migrate.then_some(new))
    }

    fn backup(&self, id: &str) -> Result<PathBuf, PortError> {
        if !valid_id(id) {
            return Err(invalid());
        }
        Ok(self
            .data_root
            .join(r"backups\php-ini")
            .join(format!("{id}.php.ini.bak")))
    }

    fn require_no_legacy_ini(&self, executable: &Path, destination: bool) -> Result<(), PortError> {
        let legacy = php_ini_path(&self.data_root, executable)?;
        if exists(&legacy)? {
            let message = if destination {
                "目标版本仍有旧版 php.ini，请先保留并移出此文件。"
            } else {
                "此版本仍有旧版 php.ini，请先在配置页完成迁移或选择保留的配置。"
            };
            return Err(PortError::Platform(format!(
                "{message}{}",
                legacy.display()
            )));
        }
        Ok(())
    }

    pub(crate) fn journal(&self, version: &str) -> PathBuf {
        self.data_root
            .join(r"operations\php")
            .join(version)
            .join("install.jsonl")
    }

    // A replay can happen after a new version has been installed in the old
    // location. Derive the quarantine names without inspecting that installation.
    fn checked_paths<'a>(
        &self,
        change: &'a PhpFileChange,
        plan: &str,
    ) -> Result<Vec<(&'a Path, PathBuf, &'a str)>, PortError> {
        let source = Path::new(&change.install_directory);
        let mut identities = change.source_identity.split('|');
        let migrate = change.destination_directory.is_some();
        if !valid_id(plan) {
            return Err(invalid());
        }
        if let Some(mode) = change.manual_removal {
            if migrate || change.journal_path.is_some() {
                return Err(invalid());
            }
            match mode {
                ManualPhpRemoval::DeleteDirectory => {
                    self.manual_layout(source)?;
                    if identities.next() != Some(change.install_directory.as_str()) {
                        return Err(invalid());
                    }
                }
                ManualPhpRemoval::Unregister => {
                    local_path(&source.join("php.exe"))?;
                    if change
                        .processes
                        .as_ref()
                        .is_some_and(|items| !items.is_empty())
                    {
                        return Err(invalid());
                    }
                }
            }
        } else {
            let version = if source
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("x86_64"))
            {
                source.parent().ok_or_else(invalid)?
            } else {
                source
            };
            let version = version
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or_else(invalid)?;
            if self.layout(version, source, migrate)?.as_deref()
                != change.destination_directory.as_deref().map(Path::new)
                || (migrate && !change.backup_paths.is_empty())
                || change
                    .journal_path
                    .as_ref()
                    .is_some_and(|p| self.journal(version) != Path::new(p))
            {
                return Err(invalid());
            }
        }
        if let Some(ini) = legacy_ini(change) {
            if php_ini_path(&self.data_root, &source.join("php.exe"))? != Path::new(ini) {
                return Err(invalid());
            }
        } else if change.ini_path.is_some()
            && change.manual_removal == Some(ManualPhpRemoval::Unregister)
        {
            return Err(invalid());
        }
        for backup in &change.backup_paths {
            let path = Path::new(backup);
            let id = path
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|s| s.strip_suffix(".php.ini.bak"))
                .ok_or_else(invalid)?;
            if self.backup(id)? != path {
                return Err(invalid());
            }
        }
        if paths(change).next().is_none() && change.source_identity == "registration" {
            return Ok(Vec::new());
        }
        let mut moves = Vec::new();
        for path in paths(change) {
            let expected = identities.next().ok_or_else(invalid)?;
            if path == source && change.manual_removal != Some(ManualPhpRemoval::Unregister) {
                if !expected.starts_with('d') {
                    return Err(invalid());
                }
            } else if !expected.starts_with('f') || expected.contains(',') {
                return Err(invalid());
            }
            moves.push((path, sibling(path, plan, "retired"), expected));
        }
        if identities.next().is_some() {
            return Err(invalid());
        }
        Ok(moves)
    }

    fn remove_empty_parents(&self, path: &Path) -> Result<(), PortError> {
        for root in [r"versions\php", r"operations\php"] {
            let root = self.data_root.join(root);
            let Ok(relative) = path.strip_prefix(&root) else {
                continue;
            };
            for parent in relative
                .ancestors()
                .skip(1)
                .filter(|p| !p.as_os_str().is_empty())
            {
                let directory = root.join(parent);
                ensure_no_reparse(&directory, true)?;
                match fs::remove_dir(directory) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => break,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(io_error(e)),
                }
            }
            break;
        }
        Ok(())
    }

    fn inspect_change(
        &self,
        executable: &Path,
        version: &str,
        migrate: bool,
        manual: Option<ManualPhpRemoval>,
    ) -> Result<PhpFileChange, PortError> {
        let executable = PathBuf::from(local_path(executable)?);
        let source = executable.parent().ok_or_else(invalid)?;
        if !executable
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("php.exe"))
        {
            return Err(invalid());
        }
        let destination = match manual {
            Some(ManualPhpRemoval::Unregister) => None,
            Some(ManualPhpRemoval::DeleteDirectory) => {
                if self.manual_layout(source)? != version {
                    return Err(not_dedicated());
                }
                None
            }
            None => self.layout(version, source, migrate)?,
        };
        if manual != Some(ManualPhpRemoval::Unregister)
            && (!exists(&executable)? || !executable.is_file())
        {
            return Err(invalid());
        }
        let mut change = PhpFileChange::install(source.to_string_lossy().into_owned());
        change.manual_removal = manual;
        if manual != Some(ManualPhpRemoval::Unregister) {
            self.require_no_legacy_ini(&executable, false)?;
            let ini = version_ini_path(&executable)?;
            if exists(&ini)? {
                if !ini.is_file() {
                    return Err(invalid());
                }
                change.ini_path = Some(local_path(&ini)?);
            }
        }
        if let Some(dest) = destination {
            if exists(&dest)? {
                return Err(PortError::Platform("目标版本目录已存在。".into()));
            }
            self.require_no_legacy_ini(&dest.join("php.exe"), true)?;
            change.destination_directory = Some(local_path(&dest)?);
        } else {
            change.processes = Some(if manual == Some(ManualPhpRemoval::Unregister) {
                Vec::new()
            } else {
                crate::php_processes::list(source)?
            });
        }
        if manual.is_none() {
            let journal = self.journal(version);
            if journal_owned(&journal, source, version)? {
                change.journal_path = Some(local_path(&journal)?);
            }
        }
        change.source_identity = paths(&change)
            .map(|path| entry_identity(path, source_access(&change, path)))
            .collect::<Result<Vec<_>, _>>()?
            .join("|");
        if manual == Some(ManualPhpRemoval::DeleteDirectory) {
            // File IDs alone survive a move into another otherwise valid PHP directory.
            change.source_identity =
                format!("{}|{}", change.install_directory, change.source_identity);
        } else if change.source_identity.is_empty() {
            change.source_identity = "registration".into();
        }
        Ok(change)
    }
}

impl PhpFileStore for WindowsPhpFileStore {
    fn inspect_manual(
        &self,
        executable: &Path,
        version: &str,
        removal: ManualPhpRemoval,
        _backup_ids: &[String],
    ) -> Result<PhpFileChange, PortError> {
        self.inspect_change(executable, version, false, Some(removal))
    }

    fn inspect(
        &self,
        executable: &Path,
        version: &str,
        migrate: bool,
        _backup_ids: &[String],
    ) -> Result<PhpFileChange, PortError> {
        self.inspect_change(executable, version, migrate, None)
    }

    fn apply(
        &self,
        change: &PhpFileChange,
        plan_id: &str,
        commit: &mut dyn FnMut() -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        let directory = Path::new(&change.install_directory);
        if change.destination_directory.is_some() == change.processes.is_some()
            || legacy_ini(change).is_some()
            || !change.backup_paths.is_empty()
        {
            return Err(invalid());
        }
        let moves = self.checked_paths(change, plan_id)?;
        if change.manual_removal != Some(ManualPhpRemoval::Unregister) {
            self.require_no_legacy_ini(&directory.join("php.exe"), false)?;
        }
        for &(source, _, expected) in &moves {
            if entry_identity(source, source_access(change, source))? != expected {
                return Err(invalid());
            }
        }
        if let Some(approved) = change
            .processes
            .as_ref()
            .filter(|_| change.manual_removal != Some(ManualPhpRemoval::Unregister))
        {
            crate::php_processes::stop(directory, approved)?;
            if identity(directory)? != moves[0].2 {
                return Err(invalid());
            }
        }
        let mut created = Vec::new();
        let mut retired = 0;
        let result = (|| {
            if let Some(dest) = &change.destination_directory {
                let dest = Path::new(dest);
                if exists(dest)? {
                    return Err(invalid());
                }
                self.require_no_legacy_ini(&dest.join("php.exe"), true)?;
                stage_migration(change, dest, plan_id, &mut created)?;
            }
            for &(source, ref staged, expected) in &moves {
                move_new(source, staged)?;
                retired += 1;
                if identity(staged)? != expected {
                    return Err(invalid());
                }
            }
            commit()
        })();
        if let Err(error) = result {
            let mut failed = Vec::new();
            for (original, staged, _) in moves[..retired].iter().rev() {
                if move_new(staged, original).is_err() {
                    failed.push(staged.as_path());
                }
            }
            for (file, original) in created.iter().rev() {
                if remove_created(file, original.as_deref())
                    .and_then(|_| self.remove_empty_parents(file))
                    .is_err()
                {
                    failed.push(file.as_path());
                }
            }
            if !failed.is_empty() {
                return Err(PortError::Platform(format!(
                    "PHP 文件回滚未完成，请检查保留的文件 {failed:?}。{error}"
                )));
            }
            return Err(error);
        }
        Ok(())
    }

    fn finish(&self, change: &PhpFileChange, plan_id: &str) -> Result<(), PortError> {
        let moves = self.checked_paths(change, plan_id)?;
        for (original, staged, approved) in &moves {
            if !exists(staged)? {
                self.remove_empty_parents(staged)?;
                continue;
            }
            let cleanup = || {
                // Old committed plans already quarantined these files. Recover
                // configuration and history before marking their cleanup complete.
                if legacy_ini(change).map(Path::new) == Some(*original)
                    || change
                        .backup_paths
                        .iter()
                        .any(|path| Path::new(path) == *original)
                {
                    if identity(staged)? != *approved {
                        return Err(invalid());
                    }
                    if exists(original)? {
                        return Err(PortError::Platform(format!(
                            "原位置已有文件，请先保留并移开该文件后重试。{}",
                            original.display()
                        )));
                    }
                    move_new(staged, original)?;
                    if identity(original)? != *approved {
                        return Err(invalid());
                    }
                    return Ok(());
                }
                let remaining = inventory(staged, Access::Exclusive)?;
                // A surviving descendant cannot stand in for the quarantined root.
                if stable_identity(&remaining[0].1)
                    != stable_identity(approved.split(',').next().unwrap())
                {
                    return Err(invalid());
                }
                // A failed directory removal can leave only part of the tree behind.
                let approved = approved
                    .split(',')
                    .map(stable_identity)
                    .collect::<std::collections::HashSet<_>>();
                if !remaining
                    .iter()
                    .all(|(_, entry)| approved.contains(stable_identity(entry)))
                {
                    return Err(invalid());
                }
                remove_entries(remaining)?;
                self.remove_empty_parents(staged)
            };
            cleanup().map_err(|e| {
                PortError::Platform(format!(
                    "变更已提交，隔离文件清理未完成，请重试。{}。{e}",
                    staged.display()
                ))
            })?;
        }
        Ok(())
    }
}

fn stable_identity(entry: &str) -> &str {
    if entry.starts_with('d') {
        // Removing children changes their parent's last-write time.
        entry.rsplitn(3, '.').last().unwrap()
    } else {
        entry
    }
}

pub(crate) fn remove_created(path: &Path, expected: Option<&str>) -> Result<(), PortError> {
    let entries = inventory(path, Access::Exclusive)?;
    if let Some(expected) = expected {
        if !expected
            .split(',')
            .eq(entries.iter().map(|(_, id)| id.as_str()))
        {
            return Err(invalid());
        }
    }
    remove_entries(entries)
}

// Delete the reverified handle, never a replacement at its old path. A directory
// that acquired a new child since enumeration must fail as non-empty.
fn remove_entries(entries: Vec<(PathBuf, String)>) -> Result<(), PortError> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    for (path, expected) in entries.into_iter().rev() {
        ensure_no_reparse(&path, false)?;
        let (file, actual) = open_entry(&path, Access::Exclusive)?;
        if stable_identity(&actual) != stable_identity(&expected) {
            return Err(invalid());
        }
        unsafe {
            SetFileInformationByHandle(
                HANDLE(file.as_raw_handle()),
                FileDispositionInfo,
                std::ptr::from_ref(&disposition).cast(),
                std::mem::size_of_val(&disposition) as u32,
            )
        }
        .map_err(|e| PortError::Platform(format!("无法删除已隔离的 PHP 文件。{e}")))?;
    }
    Ok(())
}

fn stage_migration(
    change: &PhpFileChange,
    destination: &Path,
    plan: &str,
    created: &mut Vec<(PathBuf, Option<String>)>,
) -> Result<(), PortError> {
    let old = &change.install_directory;
    let new = change.destination_directory.as_deref().unwrap();
    let source = Path::new(old);
    let temp = sibling(destination, plan, "incoming");
    let parent = destination.parent().unwrap();
    fs::create_dir_all(parent).map_err(io_error)?;
    ensure_no_reparse(parent, false)?;
    fs::create_dir(&temp).map_err(io_error)?;
    created.push((temp.clone(), None));
    let mut pending = vec![source.to_owned()];
    while let Some(directory) = pending.pop() {
        ensure_no_reparse(&directory, false)?;
        for item in children(&directory)? {
            let relative = item.strip_prefix(source).map_err(|_| invalid())?;
            let to = temp.join(relative);
            local_path(&to)?;
            ensure_no_reparse(&item, false)?;
            ensure_no_reparse(&to, true)?;
            if item.is_dir() {
                fs::create_dir(to).map_err(io_error)?;
                pending.push(item);
            } else {
                let mut output = File::create_new(to).map_err(io_error)?;
                if relative.as_os_str().eq_ignore_ascii_case("php.ini") {
                    copy_ini(&item, &mut output, old, new)?;
                } else {
                    let mut input = File::open(item).map_err(io_error)?;
                    copy_checked(&mut input, &mut output)?;
                }
            }
        }
    }
    created[0].1 = Some(identity(&temp)?);
    move_new(&temp, destination)?;
    created[0].0 = destination.to_owned();
    Ok(())
}

fn copy_ini(path: &Path, output: &mut File, old: &str, new: &str) -> Result<(), PortError> {
    let bytes = read_ini(path, 4 * 1024 * 1024)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| PortError::Platform("php.ini 不是 UTF-8 文本，未迁移。".into()))?;
    let rewritten = relocate_ini(text, old, new);
    if rewritten.len() > 4 * 1024 * 1024 || rewritten.contains('\0') {
        return Err(invalid());
    }
    copy_checked(&mut Cursor::new(rewritten.as_bytes()), output)
}

fn copy_checked(input: &mut (impl Read + Seek), output: &mut File) -> Result<(), PortError> {
    let mut count = io::copy(input, output).map_err(io_error)?;
    output.sync_all().map_err(io_error)?;
    output.rewind().map_err(io_error)?;
    input.rewind().map_err(io_error)?;
    let mut a = [0u8; 32768];
    let mut b = [0u8; 32768];
    while count > 0 {
        let size = count.min(a.len() as u64) as usize;
        input.read_exact(&mut a[..size]).map_err(io_error)?;
        output.read_exact(&mut b[..size]).map_err(io_error)?;
        if a[..size] != b[..size] {
            return Err(invalid());
        }
        count -= size as u64;
    }
    if input.read(&mut a).map_err(io_error)? != 0 || output.read(&mut b).map_err(io_error)? != 0 {
        return Err(invalid());
    }
    Ok(())
}

// Track quoted multiline values so their continuation lines never become directives.
fn relocate_ini(text: &str, old: &str, new: &str) -> String {
    rewrite_ini(text, |key, raw| {
        relocate_ini_value(key, raw?, old, new, |_, _| {})
    })
}

pub(crate) fn rewrite_ini(
    text: &str,
    mut rewrite: impl FnMut(&str, Option<&str>) -> Option<String>,
) -> String {
    let mut result = String::with_capacity(text.len());
    let mut quote = None;
    for line in text.split_inclusive(['\n', '\r']) {
        let trimmed = line.trim_start_matches('\u{feff}').trim_start();
        let (key, value) = match quote {
            Some(_) => ("", line),
            None if !trimmed.starts_with([';', '#']) && trimmed.contains('=') => {
                let (key, value) = trimmed.split_once('=').unwrap();
                (key.trim_end(), value.trim_start())
            }
            None => {
                result.push_str(line);
                continue;
            }
        };
        let mut end = value.len();
        let mut chars = value.char_indices().peekable();
        while let Some((i, c)) = chars.next() {
            match quote {
                Some('"') if c == '\\' && matches!(chars.peek(), Some((_, '\\' | '"' | '$'))) => {
                    chars.next();
                }
                Some(q) if c == q => quote = None,
                None if c == '"' || c == '\'' => quote = Some(c),
                None if c == ';' => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        let raw = value[..end].trim_end();
        if let Some(rewritten) = rewrite(key, quote.is_none().then_some(raw)) {
            result.push_str(&line[..line.len() - value.len()]);
            result.push_str(&rewritten);
            result.push_str(&value[raw.len()..]);
            continue;
        }
        result.push_str(line);
    }
    result
}

pub(crate) fn relocate_ini_value(
    key: &str,
    raw: &str,
    old: &str,
    new: &str,
    mut visit: impl FnMut(&str, &str),
) -> Option<String> {
    let list = match key.to_ascii_lowercase().as_str() {
        "include_path" | "open_basedir" | "session.save_path" => true,
        "extension_dir"
        | "extension"
        | "zend_extension"
        | "auto_prepend_file"
        | "auto_append_file"
        | "curl.cainfo"
        | "openssl.cafile"
        | "openssl.capath"
        | "doc_root"
        | "browscap"
        | "sys_temp_dir"
        | "upload_tmp_dir"
        | "error_log"
        | "soap.wsdl_cache_dir"
        | "opcache.preload"
        | "opcache.file_cache"
        | "opcache.blacklist_filename"
        | "opcache.error_log"
        | "sqlite3.extension_dir" => false,
        _ => return None,
    };
    let quote = raw
        .chars()
        .next()
        .filter(|&c| matches!(c, '"' | '\'') && raw.len() > 1 && raw.ends_with(c));
    let inner = if quote.is_some() {
        &raw[1..raw.len() - 1]
    } else {
        raw
    };
    let escape = |s: &str| s.replace("\\$", "\\\\$").replace('$', "\\$");
    let mut changed = false;
    let value = inner
        .splitn(if list { usize::MAX } else { 1 }, ';')
        .map(|part| {
            let trimmed = part.trim();
            let mut path = trimmed.replace('/', "\\");
            if quote == Some('"') {
                path = path.replace("\\\\", "\\").replace("\\$", "$");
            }
            if !path
                .get(..old.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(old))
                || !(path.len() == old.len() || path[old.len()..].starts_with('\\'))
            {
                return part.to_owned();
            }
            if path.split('\\').any(|part| part == "..") {
                visit(&path, &path);
                return part.to_owned();
            }
            changed = true;
            let mut moved = format!("{new}{}", &path[old.len()..]);
            visit(&path, &moved);
            if quote == Some('"') {
                moved = escape(&moved);
            }
            part.replacen(trimmed, &moved, 1)
        })
        .collect::<Vec<_>>()
        .join(";");
    if !changed {
        return None;
    }
    Some(match quote {
        Some('"') => format!("\"{value}\""),
        Some('\'') if !value.contains('\'') => format!("'{value}'"),
        None if !value.contains([' ', '$', ';', '\'', '#', '&', '|', '(', ')', '!']) => value,
        _ => format!("\"{}\"", escape(&value)),
    })
}

#[cfg(test)]
#[path = "php_files_tests.rs"]
mod tests;
