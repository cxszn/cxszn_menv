//! App-owned runtime shims.
//!
//! Each PHP or Composer command uses its own launcher and target record in the shared
//! user bin. Launching the original PHP preserves its DLL search directory.

use crate::path::validate_local_windows_path;
#[cfg(windows)]
use crate::php_files::move_new;
use cxszn_menv_ports::PortError;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub const PHP_SHIM_NAME: &str = "php.exe";
const TARGET_RECORD_NAME: &str = "php.target";
const TARGET_RECORD_VERSION: &str = "1";
const COMPOSER_RECORD_VERSION: &str = "composer-v1";
const MAX_EXECUTABLE_COMPARE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShimTarget {
    pub runtime_id: String,
    pub executable_path: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShimActivation {
    pub shim_path: PathBuf,
    pub target: ShimTarget,
}

pub struct ShimManager {
    bin_directory: PathBuf,
}

impl ShimManager {
    pub fn new(bin_directory: impl Into<PathBuf>) -> Result<Self, PortError> {
        let bin_directory = bin_directory.into();
        let _ = validate_local_windows_path(&bin_directory)?;
        Ok(Self { bin_directory })
    }

    pub fn default_for_current_user() -> Result<Self, PortError> {
        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .ok_or_else(|| PortError::Platform("LOCALAPPDATA is not available".to_owned()))?;
        Self::new(PathBuf::from(local_app_data).join("cxszn-menv").join("bin"))
    }

    pub fn bin_directory(&self) -> &Path {
        &self.bin_directory
    }

    pub fn validate_target(target: &ShimTarget) -> Result<String, PortError> {
        if target.runtime_id.trim().is_empty() || target.runtime_id.len() > 256 {
            return Err(PortError::InvalidPath(
                "shim runtime id must be non-empty and at most 256 bytes".to_owned(),
            ));
        }
        Self::validate_executable(&target.executable_path)
    }

    fn validate_executable(path: &Path) -> Result<String, PortError> {
        #[cfg(windows)]
        let executable = crate::php_ini::local_path(path)?;
        #[cfg(not(windows))]
        let executable = validate_local_windows_path(path)?;
        if !executable
            .rsplit_once('\\')
            .map(|(_, name)| name.eq_ignore_ascii_case(PHP_SHIM_NAME))
            .unwrap_or(false)
        {
            return Err(PortError::InvalidPath(
                "the PHP shim target must be a php.exe file".to_owned(),
            ));
        }
        Ok(executable)
    }

    fn current_default(&self) -> Result<BTreeMap<String, PathBuf>, PortError> {
        let recorded = read_target_record(&self.bin_directory.join(TARGET_RECORD_NAME))?;
        Ok(recorded
            .into_iter()
            .map(|record| ("php".into(), record.php.into()))
            .collect())
    }

    pub fn activate_php(&self, target: ShimTarget) -> Result<ShimActivation, PortError> {
        self.update_default(Some(&target), None, || Ok(()))?;
        Ok(ShimActivation {
            shim_path: self.bin_directory.join(PHP_SHIM_NAME),
            target,
        })
    }

    pub fn deactivate_php(&self, expected_target: Option<&Path>) -> Result<(), PortError> {
        self.update_default(None, expected_target, || Ok(()))
    }

    pub(crate) fn update_default(
        &self,
        target: Option<&ShimTarget>,
        expected_target: Option<&Path>,
        commit_path: impl FnOnce() -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        let before = self.current_default()?;
        let mut after = BTreeMap::new();
        if let Some(target) = target {
            Self::validate_target(target)?;
            after.insert("php".into(), target.executable_path.clone());
        }
        if let Some(expected) = expected_target {
            let expected = validate_local_windows_path(expected)?;
            if before
                .get("php")
                .is_none_or(|old| !is_same_local_path(old, Path::new(&expected)))
            {
                return Err(PortError::Platform(
                    "PHP shim target does not match the requested deactivation".to_owned(),
                ));
            }
        }
        self.sync_commands(&before, &after, None, None, commit_path)
    }

    pub(crate) fn sync_php_commands(
        &self,
        before: &BTreeMap<String, PathBuf>,
        after: &BTreeMap<String, PathBuf>,
        migration_plan: Option<&str>,
        commit_path: impl FnOnce() -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        let launcher = (!after.is_empty() && !only_removing_commands(before, after))
            .then(trusted_launcher_executable)
            .transpose()?;
        self.sync_commands(
            before,
            after,
            launcher.as_deref(),
            migration_plan,
            commit_path,
        )
    }

    fn sync_commands(
        &self,
        before: &BTreeMap<String, PathBuf>,
        after: &BTreeMap<String, PathBuf>,
        launcher: Option<&Path>,
        _migration_plan: Option<&str>,
        commit_path: impl FnOnce() -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        for commands in [before, after] {
            for (name, path) in commands {
                if !is_php_command(name)
                    && composer_php_command(name).and_then(|php| commands.get(&php)) != Some(path)
                {
                    return Err(PortError::InvalidPath(
                        "Composer 命令必须与对应的 PHP 命令指向同一安装。".into(),
                    ));
                }
            }
        }
        let names = before.keys().chain(after.keys()).collect::<BTreeSet<_>>();
        let removal = only_removing_commands(before, after);
        let needs_composer = after.keys().any(|name| name.starts_with("composer"));
        #[cfg(windows)]
        let desired_digest = needs_composer.then(|| crate::composer::release().sha256);
        #[cfg(not(windows))]
        let desired_digest: Option<&str> = if needs_composer {
            return Err(PortError::UnsupportedPlatform);
        } else {
            None
        };
        let mut previous_digest = None;
        #[cfg(windows)]
        crate::php_ini::ensure_no_reparse(&self.bin_directory, true)?;
        let host = std::env::current_exe().map_err(|error| {
            PortError::Platform(format!("resolve MEnv host executable: {error}"))
        })?;
        let mut changes = Vec::new();
        for name in &names {
            // Disabling a version must not upgrade other launchers or require their PHP to be online.
            if removal && after.contains_key(*name) {
                continue;
            }
            let paired = composer_php_command(name);
            let shim = self.bin_directory.join(format!("{name}.exe"));
            let record = shim.with_extension("target");
            let recorded = read_target_record(&record)?;
            #[cfg(windows)]
            let exists = crate::php_files::exists(&shim)?;
            #[cfg(not(windows))]
            let exists = shim
                .try_exists()
                .map_err(|error| PortError::Platform(format!("check PHP shim: {error}")))?;
            if exists {
                ensure_regular_local_file(&shim)?;
            }
            // A legacy snapshot can describe an alias that was never published.
            // An existing file still needs a matching ownership record.
            if let Some(previous) = &recorded {
                if before
                    .get(*name)
                    .is_none_or(|old| !is_same_local_path(old, Path::new(&previous.php)))
                {
                    return Err(PortError::Platform(format!(
                        "PHP shim {name} target changed outside MEnv"
                    )));
                }
                if let Some(php) = &paired {
                    if previous_digest.is_some() && previous_digest != previous.composer_digest {
                        return Err(PortError::Platform(
                            "已有 Composer 命令的组件记录不一致。".into(),
                        ));
                    }
                    previous_digest.clone_from(&previous.composer_digest);
                    if exists
                        && !executable_content_matches(
                            &shim,
                            &self.bin_directory.join(format!("{php}.exe")),
                        )?
                    {
                        return Err(PortError::Platform(format!(
                            "{name}.exe 与 {php}.exe 不匹配，已保留原文件。"
                        )));
                    }
                }
            } else if exists {
                return Err(PortError::Platform(format!(
                    "existing {name} shim is not owned by MEnv"
                )));
            }
            let desired = after.get(*name);
            if desired.is_none() && recorded.is_none() {
                continue;
            }
            let composer_digest = paired.as_ref().and(desired_digest);
            let mut keep_launcher = false;
            if let Some(path) = desired {
                Self::validate_executable(path)?;
                #[cfg(windows)]
                crate::php_ini::ensure_no_reparse(path, true)?;
                let default = self.bin_directory.join(PHP_SHIM_NAME);
                if is_same_local_path(path, &default) {
                    return Err(PortError::InvalidPath(
                        "a PHP runtime cannot alias the MEnv launcher".into(),
                    ));
                }
                if let Some(launcher) = launcher {
                    keep_launcher = exists && executable_content_matches(&shim, launcher)?;
                }
                let unchanged = keep_launcher
                    && before.get(*name) == desired
                    && recorded.as_ref().and_then(|r| r.composer_digest.as_deref())
                        == composer_digest;
                // A temporarily unavailable, unrelated PHP must not block disabling another one.
                if unchanged && !path.exists() {
                    continue;
                }
                for image in std::iter::once(host.as_path()).chain(launcher.filter(|p| *p != host))
                {
                    if executable_content_matches(path, image)? {
                        return Err(PortError::InvalidPath(
                            "a PHP runtime cannot alias the MEnv launcher".into(),
                        ));
                    }
                }
                for command in &names {
                    let owned = self.bin_directory.join(format!("{command}.exe"));
                    if owned.exists() && executable_content_matches(path, &owned)? {
                        // Only legacy same-volume PHP hard links can legitimately
                        // match the executable recorded for the old command.
                        let old = read_target_record(&owned.with_extension("target"))?.ok_or_else(
                            || PortError::InvalidPath("unowned PHP shim alias".into()),
                        )?;
                        let old = Path::new(&old.php);
                        // A migration has already renamed the verified legacy tree before publishing commands.
                        #[cfg(windows)]
                        let retired = _migration_plan.and_then(|plan| {
                            let directory = old.parent()?;
                            Some(
                                crate::php_files::sibling(directory, plan, "retired")
                                    .join("php.exe"),
                            )
                        });
                        #[cfg(windows)]
                        let old = if !old.exists() {
                            retired.as_deref().unwrap_or(old)
                        } else {
                            old
                        };
                        if command.as_str() != "php"
                            || is_same_local_path(old, &owned)
                            || !executable_content_matches(&owned, old)?
                        {
                            return Err(PortError::InvalidPath(
                                "a PHP runtime cannot alias the app-owned launcher".into(),
                            ));
                        }
                    }
                }
                if unchanged {
                    continue;
                }
            }
            changes.push((
                if keep_launcher {
                    None
                } else {
                    Some(ShimFile::new(shim, exists)?)
                },
                ShimFile::new(record, recorded.is_some())?,
                desired,
                composer_digest,
            ));
        }

        // Keep one verified copy with the commands so moving the desktop app cannot break them.
        #[cfg(windows)]
        let mut component = if removal && needs_composer {
            None
        } else {
            self.composer_change(previous_digest.as_deref(), desired_digest, launcher)?
        };
        #[cfg(not(windows))]
        let mut component: Option<(ShimFile, Option<fs::File>)> = None;
        if !changes.is_empty() || component.is_some() {
            fs::create_dir_all(&self.bin_directory).map_err(|error| {
                PortError::Platform(format!("create app shim directory: {error}"))
            })?;
        }
        let result = (|| {
            for (shim, record, target, digest) in &mut changes {
                if let Some(target) = target {
                    if let Some(shim) = shim {
                        stage_shim(target, shim, launcher)?;
                    }
                    let executable = validate_local_windows_path(target)?;
                    record
                        .create_temp()?
                        .write_all(target_record(&executable, *digest).as_bytes())
                        .map_err(|error| {
                            PortError::Platform(format!("write PHP shim target record: {error}"))
                        })?;
                }
            }
            if let Some((file, source)) = &mut component {
                if let Some(source) = source {
                    std::io::copy(source, &mut file.create_temp()?)
                        .map_err(|e| PortError::Platform(format!("复制 Composer 组件失败。{e}")))?;
                }
                file.publish(source.is_some())?;
                #[cfg(windows)]
                if source.is_some() {
                    crate::composer::verify_phar(&file.path)?;
                }
            }
            for (shim, record, target, _) in &mut changes {
                if let Some(shim) = shim {
                    shim.publish(target.is_some())?;
                }
                record.publish(target.is_some())?;
            }
            commit_path()
        })();
        let mut failures = Vec::new();
        let published = changes
            .iter()
            .rev()
            .flat_map(|(shim, record, _, _)| std::iter::once(record).chain(shim));
        for file in published.chain(component.as_ref().map(|(file, _)| file)) {
            if result.is_err() {
                file.rollback(&mut failures);
            } else if file.backed_up {
                // A running launcher may still keep the old image open.
                let _ = fs::remove_file(&file.backup);
            }
        }
        if failures.is_empty() {
            result
        } else {
            Err(PortError::Platform(format!(
                "{}; PHP shim rollback failed: {}",
                result.unwrap_err(),
                failures.join("; ")
            )))
        }
    }

    #[cfg(windows)]
    fn composer_change(
        &self,
        previous: Option<&str>,
        desired: Option<&str>,
        launcher: Option<&Path>,
    ) -> Result<Option<(ShimFile, Option<fs::File>)>, PortError> {
        if previous.is_none() && desired.is_none() {
            return Ok(None);
        }
        let path = self.bin_directory.join("composer.phar");
        let exists = crate::php_files::exists(&path)?;
        if exists {
            let digest = previous.ok_or_else(|| {
                PortError::Platform("命令目录中已有其他 composer.phar，已保留原文件。".into())
            })?;
            crate::composer::checked_copy(&path, digest).map_err(|_| {
                PortError::Platform(
                    "命令目录中的 composer.phar 已变化。请先移走该文件，再更新命令。".into(),
                )
            })?;
            if previous == desired {
                return Ok(None);
            }
        } else if desired.is_none() {
            return Ok(None);
        }
        let source = if desired.is_some() {
            let host =
                launcher.ok_or_else(|| PortError::Platform("缺少 MEnv 控制台启动器。".into()))?;
            Some(crate::composer::verify_phar(
                &host.with_file_name("composer.phar"),
            )?)
        } else {
            None
        };
        Ok(Some((ShimFile::new(path, exists)?, source)))
    }
}

fn only_removing_commands(
    before: &BTreeMap<String, PathBuf>,
    after: &BTreeMap<String, PathBuf>,
) -> bool {
    after.len() < before.len()
        && after
            .iter()
            .all(|(name, path)| before.get(name) == Some(path))
}

fn is_php_command(name: &str) -> bool {
    name == "php"
        || name
            .strip_prefix("php")
            .is_some_and(|v| v.len() == 2 && v.bytes().all(|b| b.is_ascii_digit()))
}

fn composer_php_command(name: &str) -> Option<String> {
    let php = format!("php{}", name.strip_prefix("composer")?);
    is_php_command(&php).then_some(php)
}

fn stage_shim(
    target: &Path,
    shim: &mut ShimFile,
    launcher: Option<&Path>,
) -> Result<(), PortError> {
    // Keep the legacy single-shim API compatible. Command maps always supply
    // the console launcher, including on the same volume as PHP.
    if launcher.is_none() && same_local_volume(target, &shim.temp) {
        match fs::hard_link(target, &shim.temp) {
            Ok(()) => {
                shim.staged = true;
                return Ok(());
            }
            Err(error) if is_not_same_device(&error) => {}
            Err(error) => {
                return Err(PortError::Platform(format!(
                    "create PHP shim hard link: {error}"
                )))
            }
        }
    }
    let source = match launcher {
        Some(path) => path.to_path_buf(),
        None => trusted_launcher_executable()?,
    };
    // Copy bytes only, inheriting the bin ACL and writable attributes for rollback.
    let mut source = fs::File::open(source)
        .map_err(|error| PortError::Platform(format!("open PHP launcher: {error}")))?;
    std::io::copy(&mut source, &mut shim.create_temp()?)
        .map_err(|error| PortError::Platform(format!("create PHP launcher shim: {error}")))?;
    Ok(())
}

struct ShimFile {
    path: PathBuf,
    temp: PathBuf,
    backup: PathBuf,
    existed: bool,
    staged: bool,
    backed_up: bool,
    published: bool,
}

#[cfg(not(windows))]
fn move_new(from: &Path, to: &Path) -> Result<(), PortError> {
    fs::rename(from, to).map_err(|error| PortError::Platform(format!("move PHP shim: {error}")))
}

impl ShimFile {
    fn new(path: PathBuf, existed: bool) -> Result<Self, PortError> {
        let suffix = next_operation_suffix();
        let temp = path.with_extension(format!("{suffix}.tmp"));
        let backup = path.with_extension(format!("{suffix}.bak"));
        if temp.exists() || backup.exists() {
            return Err(PortError::Platform(
                "PHP shim staging path is occupied".into(),
            ));
        }
        Ok(Self {
            path,
            temp,
            backup,
            existed,
            staged: false,
            backed_up: false,
            published: false,
        })
    }

    fn create_temp(&mut self) -> Result<fs::File, PortError> {
        let file = fs::File::create_new(&self.temp)
            .map_err(|error| PortError::Platform(format!("stage PHP shim file: {error}")))?;
        self.staged = true;
        Ok(file)
    }

    fn publish(&mut self, install: bool) -> Result<(), PortError> {
        if self.existed {
            move_new(&self.path, &self.backup)?;
            self.backed_up = true;
        }
        if install {
            move_new(&self.temp, &self.path)?;
            self.published = true;
        }
        Ok(())
    }

    fn rollback(&self, failures: &mut Vec<String>) {
        if self.published {
            if let Err(error) = fs::remove_file(&self.path) {
                failures.push(format!("remove new PHP shim file: {error}"));
            }
        } else if self.staged {
            let _ = fs::remove_file(&self.temp);
        }
        if self.backed_up {
            if let Err(error) = move_new(&self.backup, &self.path) {
                failures.push(format!("restore PHP shim file: {error}"));
            }
        }
    }
}

/// Windows reports ERROR_NOT_SAME_DEVICE (17) when a hard-link source and
/// destination resolve to different volumes.  The raw code is used instead
/// of a Windows-only dependency so the path and shim contract remain testable
/// on non-Windows hosts.
fn is_not_same_device(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(17)
}

/// Resolve aliases without treating legitimate same-volume hard links as
/// self-reference: compare canonical paths, not file identities.
pub(crate) fn is_same_local_path(first: &Path, second: &Path) -> bool {
    let key = |path: &Path| {
        let resolved = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        resolved
            .to_string_lossy()
            .replace('/', "\\")
            .trim_start_matches(r"\\?\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    key(first) == key(second)
}

fn executable_content_matches(first: &Path, second: &Path) -> Result<bool, PortError> {
    ensure_regular_local_file(first)?;
    ensure_regular_local_file(second)?;
    let length = |path: &Path| {
        fs::metadata(path)
            .map(|metadata| metadata.len())
            .map_err(|error| PortError::Platform(format!("read launcher image length: {error}")))
    };
    let first_length = length(first)?;
    if first_length != length(second)? {
        return Ok(false);
    }
    if first_length > MAX_EXECUTABLE_COMPARE_BYTES {
        return Err(PortError::InvalidPath(
            "launcher image comparison exceeds its size limit".to_owned(),
        ));
    }
    let hash = |path: &Path| -> Result<_, PortError> {
        let mut file = fs::File::open(path)
            .map_err(|error| PortError::Platform(format!("open launcher image: {error}")))?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; 8192];
        let mut total = 0u64;
        loop {
            let count = file
                .read(&mut buffer)
                .map_err(|error| PortError::Platform(format!("read launcher image: {error}")))?;
            if count == 0 {
                break;
            }
            total += count as u64;
            if total > MAX_EXECUTABLE_COMPARE_BYTES {
                return Err(PortError::InvalidPath(
                    "launcher image comparison exceeds its size limit".to_owned(),
                ));
            }
            hasher.update(&buffer[..count]);
        }
        if total != first_length {
            return Err(PortError::InvalidPath(
                "launcher image changed during comparison".to_owned(),
            ));
        }
        Ok(hasher.finalize())
    };
    Ok(hash(first)? == hash(second)?)
}

fn next_operation_suffix() -> String {
    static NEXT_OPERATION: AtomicU64 = AtomicU64::new(0);
    format!(
        "{}-{}",
        std::process::id(),
        NEXT_OPERATION.fetch_add(1, Ordering::Relaxed)
    )
}

fn same_local_volume(left: &Path, right: &Path) -> bool {
    fn drive(path: &Path) -> Option<u8> {
        let value = path.to_string_lossy();
        let bytes = value.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            Some(bytes[0].to_ascii_lowercase())
        } else {
            None
        }
    }
    matches!((drive(left), drive(right)), (Some(a), Some(b)) if a == b)
}

/// Resolve only the installed console host. Never search PATH for a launcher.
fn launcher_for_host(host: &Path) -> Result<PathBuf, PortError> {
    let name = host.file_name().unwrap_or_default();
    let launcher = if name.eq_ignore_ascii_case("cxszn-menv.exe") {
        host.to_path_buf()
    } else if name.eq_ignore_ascii_case("MEnv.exe") {
        #[cfg(windows)]
        let host = crate::catalog::checked_client_executable(host)?;
        let bin = host.with_file_name("bin");
        match fs::symlink_metadata(&bin) {
            Ok(_) => bin.join("cxszn-menv.exe"),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                host.with_file_name("cxszn-menv.exe")
            }
            Err(error) => {
                return Err(PortError::Platform(format!(
                    "check MEnv launcher directory: {error}"
                )))
            }
        }
    } else {
        return Err(PortError::Platform(
            "PHP activation requires the MEnv console launcher".into(),
        ));
    };
    #[cfg(windows)]
    return crate::catalog::checked_client_executable(&launcher);
    #[cfg(not(windows))]
    {
        ensure_regular_local_file(&launcher)?;
        Ok(launcher)
    }
}

fn trusted_launcher_executable() -> Result<PathBuf, PortError> {
    let host = std::env::current_exe().map_err(|error| {
        PortError::Platform(format!("resolve MEnv launcher executable: {error}"))
    })?;
    launcher_for_host(&host)
}

#[cfg(windows)]
fn launch_command(current: &Path) -> Result<(std::process::Command, Option<fs::File>), PortError> {
    let bin = current
        .parent()
        .ok_or_else(|| PortError::InvalidPath("missing PHP shim directory".into()))?;
    let record = read_target_record(&current.with_extension("target"))?
        .ok_or_else(|| PortError::Platform("命令记录缺失，请在环境管理中更新命令。".into()))?;
    let target = PathBuf::from(record.php);
    // All runtime targets must be named php.exe. A version command may never
    // redirect through the default command, even across launcher upgrades.
    if is_same_local_path(&target, &bin.join(PHP_SHIM_NAME))
        || executable_content_matches(&target, current)?
    {
        return Err(PortError::InvalidPath(
            "PHP target cannot point back to a launcher".into(),
        ));
    }
    let data_root = bin
        .parent()
        .ok_or_else(|| PortError::InvalidPath("missing MEnv data directory".into()))?;
    let mut ini = crate::php_ini::version_ini_path(&target)?;
    if !ini.is_file() {
        let legacy = crate::php_ini::php_ini_path(data_root, &target)?;
        if legacy.is_file()
            && crate::SqliteEnvironmentStore::new(data_root.join("state-rust.sqlite3"), None)
                .recorded_managed_php(&target)?
        {
            ini = legacy;
        }
    }
    let mut command = std::process::Command::new(&target);
    // Keep PHP's recovery mode usable if the bundle is damaged. Composer owns its -n.
    if record.composer_digest.is_none()
        && std::env::args_os()
            .nth(1)
            .is_some_and(|arg| arg == "-n" || arg == "--no-php-ini")
    {
        command.env_remove("MENV_IMAGICK_DIR");
    } else {
        crate::php_extension_probe::configure_imagick(&mut command, &target)?;
    }
    if ini.is_file() {
        // PHP gives explicit -n and -c precedence over PHPRC.
        command.env("PHPRC", ini);
    }
    let Some(digest) = record.composer_digest else {
        return Ok((command, None));
    };
    let name = current
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let mismatch = || PortError::InvalidPath("Composer 与 PHP 命令不匹配，请更新命令。".into());
    let php = composer_php_command(&name).ok_or_else(mismatch)?;
    let paired = read_target_record(&bin.join(format!("{php}.target")))?.ok_or_else(mismatch)?;
    if digest != crate::composer::release().sha256
        || !is_same_local_path(&target, Path::new(&paired.php))
    {
        return Err(mismatch());
    }
    let phar = bin.join("composer.phar");
    let guard = crate::composer::verify_phar(&phar)?;
    // Composer scripts invoking php by name should use the same runtime as the PHAR.
    let php_dir = target.parent().ok_or_else(mismatch)?;
    let inherited = std::env::var_os("PATH");
    let path = std::env::join_paths(
        std::iter::once(php_dir.to_path_buf())
            .chain(inherited.iter().flat_map(std::env::split_paths)),
    )
    .map_err(|_| PortError::InvalidPath("无法为 Composer 设置 PHP 搜索路径。".into()))?;
    crate::composer::prepare_openssl(&mut command, &target)?;
    command.arg(phar).env("PATH", path);
    Ok((command, Some(guard)))
}

/// Dispatch PHP and Composer before running the native CLI or GUI.
#[cfg(windows)]
pub fn run_php_shim_if_invoked() -> Option<i32> {
    let current = std::env::current_exe().ok()?;
    let stem = current.file_stem()?.to_str()?.to_ascii_lowercase();
    if (!is_php_command(&stem) && composer_php_command(&stem).is_none())
        || !current.extension()?.eq_ignore_ascii_case("exe")
    {
        return None;
    }
    // Keep the verified PHAR open without write/delete sharing until PHP exits.
    let (mut command, _guard) = match launch_command(&current) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("MEnv 无法运行 {stem}，请在环境管理中更新命令。{error}");
            return Some(1);
        }
    };
    command.args(std::env::args_os().skip(1));
    match command.status() {
        Ok(status) => Some(status.code().unwrap_or(1)),
        Err(error) => {
            eprintln!("MEnv 无法启动 PHP，请检查对应版本是否仍可用。{error}");
            Some(1)
        }
    }
}

#[cfg(not(windows))]
pub fn run_php_shim_if_invoked() -> Option<i32> {
    None
}

fn ensure_regular_local_file(path: &Path) -> Result<(), PortError> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|error| PortError::Platform(format!("read PHP executable metadata: {error}")))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(PortError::InvalidPath(
            "PHP shim target must be a regular non-symlink file".to_owned(),
        ));
    }
    Ok(())
}

#[derive(Debug)]
struct CommandRecord {
    php: String,
    composer_digest: Option<String>,
}

fn read_target_record(path: &Path) -> Result<Option<CommandRecord>, PortError> {
    #[cfg(windows)]
    crate::php_ini::ensure_no_reparse(path, true)?;
    match fs::read_to_string(path) {
        Ok(value) => {
            let mut lines = value.lines();
            let composer = path
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| composer_php_command(&s.to_ascii_lowercase()))
                .is_some();
            let version = if composer {
                COMPOSER_RECORD_VERSION
            } else {
                TARGET_RECORD_VERSION
            };
            if lines.next() != Some(version) {
                return Err(PortError::Platform(
                    "PHP shim target record has an unsupported version".to_owned(),
                ));
            }
            let php =
                ShimManager::validate_executable(Path::new(lines.next().unwrap_or_default()))?;
            let composer_digest = if composer {
                let digest = lines.next().unwrap_or_default();
                if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(PortError::InvalidPath(
                        "Composer 命令记录缺少组件摘要。".into(),
                    ));
                }
                Some(digest.to_owned())
            } else {
                None
            };
            if lines.next().is_some() {
                return Err(PortError::InvalidPath(
                    "命令记录格式无效，请更新命令。".into(),
                ));
            }
            Ok(Some(CommandRecord {
                php,
                composer_digest,
            }))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(PortError::Platform(format!(
            "read PHP shim target record: {error}"
        ))),
    }
}

fn target_record(target: &str, digest: Option<&str>) -> String {
    match digest {
        Some(digest) => format!("{COMPOSER_RECORD_VERSION}\n{target}\n{digest}\n"),
        None => format!("{TARGET_RECORD_VERSION}\n{target}\n"),
    }
}

#[cfg(all(test, windows))]
#[path = "composer_live_tests.rs"]
mod composer_live_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn write_target_record_file(path: &Path, target: &str) -> std::io::Result<()> {
        fs::write(path, target_record(target, None))
    }

    #[test]
    fn launcher_and_record_names_are_limited_to_php_commands() {
        for (command, valid) in [
            ("php", true),
            ("php56", true),
            ("php83", true),
            ("php85", true),
            ("php8", false),
            ("php830", false),
            ("php.exe", false),
            ("php-cgi", false),
            ("../php", false),
        ] {
            assert_eq!(is_php_command(command), valid, "{command}");
        }
        assert!(launcher_for_host(Path::new("other.exe")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn composer_never_dispatches_a_php_record_or_an_unverified_phar() {
        let root = std::env::temp_dir().join(format!("menv-composer-{}", next_operation_suffix()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let php = root.join("php.exe");
        let phar = bin.join("composer.phar");
        let shim = bin.join("composer83.exe");
        let record = shim.with_extension("target");
        fs::write(&php, b"real php").unwrap();
        fs::write(&phar, b"tampered").unwrap();
        fs::write(&shim, b"console").unwrap();
        fs::write(bin.join("php83.exe"), b"console").unwrap();
        write_target_record_file(&bin.join("php83.target"), php.to_str().unwrap()).unwrap();
        for value in [
            target_record(php.to_str().unwrap(), None),
            format!("composer-v1\n{}\ncomposer.phar\n", php.display()),
            format!(
                "composer-v1\n{}\n{}\nextra\n",
                php.display(),
                phar.display()
            ),
            format!(
                "composer-v1\n{}\n{}\n",
                php.display(),
                root.join("other.phar").display()
            ),
        ] {
            fs::write(&record, value).unwrap();
            assert!(read_target_record(&record).is_err());
        }
        fs::write(
            &record,
            target_record(
                php.to_str().unwrap(),
                Some(crate::composer::release().sha256),
            ),
        )
        .unwrap();
        assert!(launch_command(&shim).is_err());
        fs::remove_file(&phar).unwrap();
        assert!(launch_command(&shim).is_err());
        let after = BTreeMap::from([("php".into(), php.clone()), ("composer".into(), php)]);
        let launcher = root.join("cxszn-menv.exe");
        fs::write(&launcher, b"console").unwrap();
        let result = ShimManager::new(&bin).unwrap().sync_commands(
            &BTreeMap::new(),
            &after,
            Some(&launcher),
            None,
            || panic!("missing PHAR"),
        );
        assert!(result.is_err());
        assert!(!bin.join("php.exe").exists() && !bin.join("composer.exe").exists());
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn composer_removal_and_rollback_follow_the_paired_php_without_needing_the_phar() {
        let root = std::env::temp_dir().join(format!("menv-composer-{}", next_operation_suffix()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let manager = ShimManager::new(&bin).unwrap();
        let php = root.join("php.exe");
        fs::write(&php, b"real php").unwrap();
        let mut before = BTreeMap::new();
        for suffix in ["", "83"] {
            let php_name = format!("php{suffix}");
            let composer = format!("composer{suffix}");
            write_target_record_file(
                &bin.join(format!("{php_name}.target")),
                php.to_str().unwrap(),
            )
            .unwrap();
            fs::write(
                bin.join(format!("{composer}.target")),
                format!(
                    "composer-v1\n{}\n{}\n",
                    php.display(),
                    crate::composer::release().sha256
                ),
            )
            .unwrap();
            for name in [php_name, composer] {
                fs::write(bin.join(format!("{name}.exe")), b"console").unwrap();
                before.insert(name, php.clone());
            }
        }
        let remove = |commands: &BTreeMap<String, PathBuf>| {
            manager.sync_commands(commands, &BTreeMap::new(), None, None, || {
                assert_eq!(fs::read_dir(&bin).unwrap().count(), 8); // Backups only.
                assert!(!bin.join("composer83.exe").exists());
                Err(PortError::Platform("PATH conflict".into()))
            })
        };
        let mut unpaired = before.clone();
        unpaired.remove("php83");
        assert!(matches!(remove(&unpaired), Err(PortError::InvalidPath(_))));
        let mut mismatch = before.clone();
        mismatch.insert("composer".into(), root.join("other/php.exe"));
        assert!(matches!(remove(&mismatch), Err(PortError::InvalidPath(_))));
        assert!(
            matches!(remove(&before), Err(PortError::Platform(message)) if message == "PATH conflict")
        );
        for name in before.keys() {
            assert_eq!(
                fs::read(bin.join(format!("{name}.exe"))).unwrap(),
                b"console"
            );
            assert!(bin.join(format!("{name}.target")).exists());
        }
        let foreign = bin.join("composer83.exe");
        fs::write(&foreign, b"foreign").unwrap();
        assert!(manager
            .sync_commands(&before, &BTreeMap::new(), None, None, || panic!(
                "foreign file"
            ))
            .is_err());
        assert_eq!(fs::read(&foreign).unwrap(), b"foreign");
        fs::write(&foreign, b"console").unwrap();
        manager
            .sync_commands(&before, &BTreeMap::new(), None, None, || Ok(()))
            .unwrap();
        assert_eq!(fs::read_dir(&bin).unwrap().count(), 0);
        assert_eq!(fs::read(&php).unwrap(), b"real php");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn publishing_a_shim_never_overwrites_a_new_foreign_file() {
        let root = std::env::temp_dir().join(format!("menv-shim-race-{}", next_operation_suffix()));
        fs::create_dir(&root).unwrap();
        let path = root.join("composer.exe");
        let mut shim = ShimFile::new(path.clone(), false).unwrap();
        shim.create_temp().unwrap().write_all(b"console").unwrap();
        fs::write(&path, b"foreign").unwrap();
        let result = shim.publish(true);
        let contents = fs::read(&path).unwrap();
        fs::remove_dir_all(root).unwrap();
        assert!(result.is_err());
        assert_eq!(contents, b"foreign");
    }

    #[cfg(windows)]
    #[test]
    fn launcher_prefers_installed_bin_and_keeps_flat_development_layout() {
        let root = std::env::temp_dir().join(format!("menv-layout-{}", next_operation_suffix()));
        fs::create_dir(&root).unwrap();
        let host = root.join("MEnv.exe");
        let flat = root.join("cxszn-menv.exe");
        let bin = root.join("bin");
        let installed = bin.join("cxszn-menv.exe");
        fs::write(&host, b"desktop fixture").unwrap();
        fs::write(&flat, b"flat console fixture").unwrap();
        let development = launcher_for_host(&host);
        fs::create_dir(&bin).unwrap();
        let missing = launcher_for_host(&host);
        fs::write(&installed, b"installed console fixture").unwrap();
        let bundled = launcher_for_host(&host);
        let cli = launcher_for_host(&installed);

        let redirected = root.join("redirected");
        fs::rename(&bin, &redirected).unwrap();
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        let junction = std::process::Command::new(powershell)
            .args([
                "-NoProfile", "-NonInteractive", "-Command",
                "New-Item -ItemType Junction -Path $env:MENV_TEST_LINK -Target $env:MENV_TEST_TARGET -ErrorAction Stop",
            ])
            .env("MENV_TEST_LINK", &bin)
            .env("MENV_TEST_TARGET", &redirected)
            .output()
            .unwrap();
        assert!(
            junction.status.success(),
            "{}",
            String::from_utf8_lossy(&junction.stderr)
        );
        let reparse = launcher_for_host(&host);
        fs::write(redirected.join("php.exe"), b"real PHP").unwrap();
        let commands = BTreeMap::from([("php83".into(), bin.join("php.exe"))]);
        let redirected_target = ShimManager::new(root.join("commands"))
            .unwrap()
            .sync_commands(&BTreeMap::new(), &commands, Some(&flat), None, || Ok(()));
        fs::remove_dir(&bin).unwrap();
        fs::remove_dir_all(&root).unwrap();

        assert_eq!(development.unwrap(), flat);
        assert!(missing.is_err());
        assert_eq!(bundled.unwrap(), installed);
        assert_eq!(cli.unwrap(), installed);
        assert!(matches!(reparse, Err(PortError::InvalidPath(_))));
        assert!(matches!(redirected_target, Err(PortError::InvalidPath(_))));
    }

    #[cfg(windows)]
    #[test]
    fn version_launcher_resolves_its_own_record_and_only_its_targets_config() {
        use cxszn_menv_domain::{
            Architecture, EnvironmentSnapshot, RuntimeFamily, RuntimeId, RuntimeRecord,
            RuntimeSource,
        };
        use cxszn_menv_ports::EnvironmentStore;
        let root = std::env::temp_dir().join(format!("menv-launcher-{}", next_operation_suffix()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let shim = bin.join("php83.exe");
        fs::write(&shim, b"launcher").unwrap();
        let target = root.join("php.exe");
        fs::write(&target, b"real php").unwrap();
        let record = shim.with_extension("target");
        write_target_record_file(&record, target.to_str().unwrap()).unwrap();
        let (command, _) = launch_command(&shim).unwrap();
        assert_eq!(command.get_program(), target.as_os_str());
        assert_eq!(command.get_envs().count(), 0);
        let legacy = crate::php_ini::php_ini_path(&root, &target).unwrap();
        fs::create_dir_all(legacy.parent().unwrap()).unwrap();
        fs::write(&legacy, b"memory_limit=128M").unwrap();
        let db = root.join("state-rust.sqlite3");
        assert!(launch_command(&shim).unwrap().0.get_envs().next().is_none());
        assert!(!db.exists());
        let store = crate::SqliteEnvironmentStore::new(&db, None);
        let save = |source| {
            store
                .save(&EnvironmentSnapshot {
                    runtimes: vec![RuntimeRecord::discovered(
                        RuntimeId::windows_php(target.to_str().unwrap()).unwrap(),
                        RuntimeFamily::Php,
                        "8.3.35",
                        Architecture::X64,
                        target.to_string_lossy().into_owned(),
                        source,
                    )],
                    ..Default::default()
                })
                .unwrap()
        };
        save(RuntimeSource::Manual);
        assert!(launch_command(&shim).unwrap().0.get_envs().next().is_none());
        save(RuntimeSource::ManagedCatalog);
        assert_eq!(
            launch_command(&shim)
                .unwrap()
                .0
                .get_envs()
                .next()
                .unwrap()
                .1,
            Some(legacy.as_os_str())
        );
        let ini = target.with_file_name("php.ini");
        fs::write(&ini, b"memory_limit=256M").unwrap();
        assert_eq!(
            launch_command(&shim)
                .unwrap()
                .0
                .get_envs()
                .next()
                .unwrap()
                .1,
            Some(ini.as_os_str())
        );
        save(RuntimeSource::Manual);
        let (command, _) = launch_command(&shim).unwrap();
        assert_eq!(
            command.get_envs().next().unwrap(),
            ("PHPRC".as_ref(), Some(ini.as_os_str()))
        );
        for invalid in [
            bin.join("php.exe"),
            bin.join("php83.exe"),
            root.join("other.exe"),
        ] {
            fs::write(&invalid, b"other").unwrap();
            write_target_record_file(&record, invalid.to_str().unwrap()).unwrap();
            assert!(launch_command(&shim).is_err(), "{invalid:?}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn migrating_legacy_hardlink_uses_the_retired_original_for_comparison() {
        let root = std::env::temp_dir().join(format!("menv-old-link-{}", next_operation_suffix()));
        let bin = root.join("bin");
        let old = root.join("x86_64");
        let next = root.join("client").join("php.exe");
        let launcher = root.join("cxszn-menv.exe");
        for dir in [&bin, &old, next.parent().unwrap()] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(&launcher, b"console").unwrap();
        let php = old.join("php.exe");
        fs::write(&php, b"legacy php").unwrap();
        fs::copy(&php, &next).unwrap();
        fs::hard_link(&php, bin.join("php.exe")).unwrap();
        write_target_record_file(&bin.join("php.target"), php.to_str().unwrap()).unwrap();
        let before = BTreeMap::from([("php".into(), php)]);
        let after = BTreeMap::from([("php".into(), next.clone()), ("php83".into(), next)]);
        let plan = "dc21610b-b4bc-453a-b15d-801362954397";
        fs::rename(&old, root.join(format!(".x86_64.{plan}.retired"))).unwrap();
        let manager = ShimManager::new(&bin).unwrap();
        manager
            .sync_commands(&before, &after, Some(&launcher), Some(plan), || Ok(()))
            .unwrap();
        assert_eq!(fs::read(bin.join("php.exe")).unwrap(), b"console");
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn removal_preserves_unavailable_php_and_legacy_launchers_across_client_upgrades() {
        let root = std::env::temp_dir().join(format!("menv-remove-{}", next_operation_suffix()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let manager = ShimManager::new(&bin).unwrap();
        let launcher = root.join("cxszn-menv.exe");
        fs::write(&launcher, b"new launcher").unwrap();
        let missing = root.join("83/php.exe");
        let after = BTreeMap::from([("php".into(), missing.clone()), ("php83".into(), missing)]);
        let mut before = after.clone();
        before.insert("php85".into(), root.join("85/php.exe"));
        for (name, target) in &before {
            fs::write(bin.join(format!("{name}.exe")), b"legacy launcher").unwrap();
            write_target_record_file(
                &bin.join(format!("{name}.target")),
                target.to_str().unwrap(),
            )
            .unwrap();
        }
        let failed = manager.sync_commands(&before, &after, Some(&launcher), None, || {
            assert!(!bin.join("php85.exe").exists());
            Err(PortError::Platform("PATH conflict".into()))
        });
        assert!(matches!(failed, Err(PortError::Platform(message)) if message == "PATH conflict"));
        assert!(bin.join("php85.exe").is_file() && bin.join("php85.target").is_file());
        manager
            .sync_php_commands(&before, &after, None, || Ok(()))
            .unwrap();
        assert!(!bin.join("php85.exe").exists() && !bin.join("php85.target").exists());
        for name in after.keys() {
            assert_eq!(
                fs::read(bin.join(format!("{name}.exe"))).unwrap(),
                b"legacy launcher"
            );
            assert!(bin.join(format!("{name}.target")).is_file());
        }
        assert_eq!(fs::read_dir(&bin).unwrap().count(), 4);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn syncs_default_and_version_commands_and_restores_all_on_path_failure() {
        let root = std::env::temp_dir().join(format!("menv-commands-{}", next_operation_suffix()));
        let bin = root.join("bin");
        let manager = ShimManager::new(&bin).unwrap();
        let launcher = root.join("cxszn-menv.exe");
        fs::create_dir_all(&bin).unwrap();
        fs::write(&launcher, b"current console launcher").unwrap();
        let php = |version: &str| {
            let dir = root.join(version);
            fs::create_dir_all(&dir).unwrap();
            let exe = dir.join("php.exe");
            fs::write(&exe, version).unwrap();
            exe
        };
        let first = php("8.3.1");
        let second = php("8.3.2");
        let third = php("8.5.1");
        let legacy = BTreeMap::from([
            ("php".into(), first.clone()),
            ("php83".into(), first.clone()),
        ]);
        fs::hard_link(&first, bin.join("php.exe")).unwrap();
        write_target_record_file(&bin.join("php.target"), first.to_str().unwrap()).unwrap();
        fs::write(bin.join("unrelated.exe"), b"other").unwrap();
        let mut enabled = legacy.clone();
        enabled.insert("php85".into(), third.clone());
        let store = crate::WindowsUserPathStore::new(&bin).unwrap();
        let raw = format!("C:\\Tools;;D:\\Other;{}", bin.display());
        let original = crate::path::UserPathSnapshot {
            entries: crate::path::split_path(&raw),
            hash: crate::path_hash(&raw),
            raw,
            value_type: crate::path::PathValueType::ExpandSz,
        };
        let registry = std::cell::RefCell::new(original.clone());
        let mut saved = 0;
        let failure = manager.sync_commands(&legacy, &enabled, Some(&launcher), None, || {
            store.update_path_with(
                true,
                || Ok(registry.borrow().clone()),
                |next| {
                    *registry.borrow_mut() = next.clone();
                    Ok(())
                },
                || Ok(()),
                |entries| {
                    saved += 1;
                    assert_eq!(entries[0], bin.to_string_lossy());
                    assert!(bin.join("php85.exe").is_file());
                    Err(PortError::Platform("SQLite save failed".into()))
                },
            )
        });
        assert!(failure.is_err());
        assert_eq!(saved, 1);
        assert_eq!(*registry.borrow(), original);
        assert_eq!(fs::read(bin.join("php.exe")).unwrap(), b"8.3.1");
        assert_eq!(
            read_target_record(&bin.join("php.target"))
                .unwrap()
                .map(|record| record.php)
                .as_deref(),
            first.to_str()
        );
        assert_eq!(fs::read(bin.join("unrelated.exe")).unwrap(), b"other");
        assert_eq!(fs::read_dir(&bin).unwrap().count(), 3);
        manager
            .sync_commands(&legacy, &enabled, Some(&launcher), None, || Ok(()))
            .unwrap();
        let check = |commands: &BTreeMap<String, PathBuf>| {
            for key in ["php", "php83", "php85"] {
                let shim = bin.join(format!("{key}.exe"));
                let record = bin.join(format!("{key}.target"));
                if let Some(target) = commands.get(key) {
                    assert_eq!(fs::read(&shim).unwrap(), b"current console launcher");
                    assert_eq!(
                        read_target_record(&record)
                            .unwrap()
                            .map(|r| r.php)
                            .as_deref(),
                        target.to_str()
                    );
                } else {
                    assert!(!shim.exists() && !record.exists());
                }
            }
            assert_eq!(fs::read(bin.join("unrelated.exe")).unwrap(), b"other");
            assert_eq!(fs::read(&first).unwrap(), b"8.3.1");
        };
        check(&enabled);
        use std::os::windows::fs::OpenOptionsExt;
        // A running launcher can deny delete sharing. Retarget its record only.
        let busy = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(bin.join("php.exe"))
            .unwrap();
        let changed = BTreeMap::from([
            ("php".into(), third.clone()),
            ("php83".into(), second.clone()),
        ]);
        // Deny replacing the second record after the first record has changed.
        let locked_record = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(bin.join("php83.target"))
            .unwrap();
        assert!(manager
            .sync_commands(&enabled, &changed, Some(&launcher), None, || panic!(
                "premature PATH commit"
            ))
            .is_err());
        check(&enabled);
        drop(locked_record);
        let result = manager.sync_commands(&enabled, &changed, Some(&launcher), None, || {
            check(&changed);
            Err(PortError::Platform("PATH conflict".into()))
        });
        assert!(result.is_err());
        check(&enabled);
        manager
            .sync_commands(&enabled, &changed, Some(&launcher), None, || Ok(()))
            .unwrap();
        check(&changed);
        drop(busy);
        let only_minor = BTreeMap::from([("php83".into(), second)]);
        manager
            .sync_commands(&changed, &only_minor, Some(&launcher), None, || Ok(()))
            .unwrap();
        check(&only_minor);
        manager
            .sync_commands(&only_minor, &BTreeMap::new(), None, None, || Ok(()))
            .unwrap();
        check(&BTreeMap::new());
        assert_eq!(fs::read_dir(&bin).unwrap().count(), 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn staging_preserves_existing_files_and_does_not_copy_readonly_attributes() {
        let root = std::env::temp_dir().join(format!("menv-stage-{}", next_operation_suffix()));
        fs::create_dir_all(&root).unwrap();
        let launcher = root.join("cxszn-menv.exe");
        let mut staged = ShimFile::new(root.join("staged.exe"), false).unwrap();
        let temp = staged.temp.clone();
        fs::write(&launcher, b"launcher").unwrap();
        let original = fs::metadata(&launcher).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&launcher, readonly).unwrap();
        stage_shim(&root.join("php.exe"), &mut staged, Some(&launcher)).unwrap();
        let copy_is_readonly = fs::metadata(&temp).unwrap().permissions().readonly();
        fs::set_permissions(&launcher, original.clone()).unwrap();
        fs::set_permissions(&temp, original).unwrap();
        fs::write(&temp, b"third party").unwrap();
        staged.staged = false;
        let collision = stage_shim(&root.join("php.exe"), &mut staged, Some(&launcher));
        staged.rollback(&mut Vec::new());
        let remaining = fs::read(&temp).unwrap();
        fs::remove_dir_all(root).unwrap();
        assert!(
            !copy_is_readonly,
            "rollback must be able to remove its own file"
        );
        assert!(collision.is_err());
        assert_eq!(remaining, b"third party");
    }

    #[cfg(windows)]
    #[test]
    fn legacy_single_shim_restores_the_previous_php_when_path_write_fails() {
        let root = std::env::temp_dir().join(format!("menv-legacy-{}", next_operation_suffix()));
        let manager = ShimManager::new(root.join("bin")).unwrap();
        let target = |name: &str| {
            let dir = root.join(name);
            fs::create_dir_all(&dir).unwrap();
            let executable_path = dir.join("php.exe");
            fs::write(&executable_path, name).unwrap();
            ShimTarget {
                runtime_id: name.into(),
                executable_path,
            }
        };
        let original = target("8.3");
        manager.activate_php(original.clone()).unwrap();
        let fail = || Err(PortError::Platform("PATH write failed".into()));
        assert!(manager
            .update_default(Some(&target("8.5")), None, fail)
            .is_err());
        assert!(manager
            .update_default(None, Some(&original.executable_path), fail)
            .is_err());
        assert_eq!(fs::read(root.join("bin/php.exe")).unwrap(), b"8.3");
        assert_eq!(
            manager.current_default().unwrap()["php"],
            original.executable_path
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn refuses_foreign_files_and_cross_command_launcher_aliases_before_path_write() {
        let root = std::env::temp_dir().join(format!("menv-foreign-{}", next_operation_suffix()));
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let manager = ShimManager::new(&bin).unwrap();
        let target = root.join("php.exe");
        let launcher = root.join("cxszn-menv.exe");
        fs::write(&target, b"real php").unwrap();
        fs::write(&launcher, b"new launcher").unwrap();
        let foreign = bin.join("php83.exe");
        fs::write(&foreign, b"foreign").unwrap();
        let desired = BTreeMap::from([
            ("php".into(), target.clone()),
            ("php83".into(), target.clone()),
        ]);
        assert!(manager
            .sync_commands(
                &BTreeMap::new(),
                &desired,
                Some(&launcher),
                None,
                || panic!("unexpected PATH write")
            )
            .is_err());
        assert_eq!(fs::read(&foreign).unwrap(), b"foreign");
        assert!(!bin.join("php.exe").exists());
        write_target_record_file(&bin.join("php83.target"), target.to_str().unwrap()).unwrap();
        let existing = BTreeMap::from([("php83".into(), target)]);
        let alias = root.join("external").join("php.exe");
        fs::create_dir_all(alias.parent().unwrap()).unwrap();
        fs::hard_link(&foreign, &alias).unwrap();
        for invalid in [alias, bin.join("php83.exe"), bin.join("php.exe")] {
            let mut after = existing.clone();
            after.insert("php".into(), invalid);
            assert!(manager
                .sync_commands(&existing, &after, Some(&launcher), None, || panic!(
                    "unexpected PATH write"
                ))
                .is_err());
            assert_eq!(fs::read(&foreign).unwrap(), b"foreign");
            assert!(!bin.join("php.exe").exists());
        }
        let duplicate = root.join("external").join("php.exe");
        fs::remove_file(&duplicate).unwrap();
        fs::copy(&launcher, &duplicate).unwrap();
        fs::copy(&launcher, &foreign).unwrap();
        write_target_record_file(&bin.join("php83.target"), duplicate.to_str().unwrap()).unwrap();
        let unchanged = BTreeMap::from([("php83".into(), duplicate)]);
        assert!(manager
            .sync_commands(&unchanged, &unchanged, Some(&launcher), None, || Ok(()))
            .is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn accepts_only_php_executables_as_targets() {
        let target = ShimTarget {
            runtime_id: "php-8.3-x64".to_owned(),
            executable_path: PathBuf::from(r"C:\php\php.exe"),
        };
        assert_eq!(
            ShimManager::validate_target(&target).expect("valid target"),
            r"C:\php\php.exe"
        );
        let invalid = ShimTarget {
            executable_path: PathBuf::from(r"C:\php\php.cmd"),
            ..target
        };
        assert!(ShimManager::validate_target(&invalid).is_err());
    }

    #[test]
    fn rejects_untrusted_target_paths() {
        for path in [
            r"C:\php\..\php.exe",
            r"\\server\share\php.exe",
            r"relative\php.exe",
            r"C:\php\php.ps1",
        ] {
            let target = ShimTarget {
                runtime_id: "php".to_owned(),
                executable_path: PathBuf::from(path),
            };
            assert!(ShimManager::validate_target(&target).is_err(), "{path}");
        }
    }

    #[test]
    fn cross_volume_targets_use_the_native_launcher_path() {
        assert!(!same_local_volume(
            Path::new(r"R:\App\Env\php\php8.5.11\php.exe"),
            Path::new(r"C:\Users\demo\AppData\Local\cxszn-menv\bin")
        ));
        assert!(same_local_volume(
            Path::new(r"C:\php\php.exe"),
            Path::new(r"C:\Users\demo\AppData\Local\cxszn-menv\bin")
        ));
        assert!(!same_local_volume(
            Path::new(r"relative\php.exe"),
            Path::new(r"C:\Users\demo\AppData\Local\cxszn-menv\bin")
        ));
    }

    #[test]
    fn only_not_same_device_hard_link_errors_trigger_launcher_fallback() {
        assert!(is_not_same_device(&std::io::Error::from_raw_os_error(17)));
        assert!(!is_not_same_device(&std::io::Error::from_raw_os_error(5)));
        assert!(!is_not_same_device(&std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "permission denied",
        )));
    }

    #[test]
    fn rollback_restores_old_shim_when_record_backup_did_not_complete() {
        let root = std::env::temp_dir().join(format!(
            "cxszn-menv-shim-rollback-{}",
            next_operation_suffix()
        ));
        fs::create_dir_all(&root).expect("create rollback fixture");
        let shim = root.join(PHP_SHIM_NAME);
        let record = root.join(TARGET_RECORD_NAME);
        let mut shim_file = ShimFile::new(shim.clone(), true).unwrap();
        let mut record_file = ShimFile::new(record.clone(), true).unwrap();
        fs::write(&shim, b"old shim").unwrap();
        fs::write(&record, b"old record").unwrap();
        shim_file
            .create_temp()
            .unwrap()
            .write_all(b"new shim")
            .unwrap();
        record_file
            .create_temp()
            .unwrap()
            .write_all(b"new record")
            .unwrap();
        // Failure between backing up the shim and moving the old record.
        fs::rename(&shim, &shim_file.backup).unwrap();
        shim_file.backed_up = true;
        let mut failures = Vec::new();
        record_file.rollback(&mut failures);
        shim_file.rollback(&mut failures);
        assert!(failures.is_empty(), "rollback failed: {failures:?}");
        assert_eq!(fs::read(&shim).unwrap(), b"old shim");
        assert_eq!(fs::read(&record).unwrap(), b"old record");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
        fs::remove_dir_all(root).expect("remove rollback fixture");
    }

    #[cfg(windows)]
    #[test]
    fn rejects_alias_of_the_host_on_first_activation_before_creating_bin() {
        let host = std::env::current_exe().expect("test host");
        assert!(fs::metadata(&host).expect("host metadata").len() <= MAX_EXECUTABLE_COMPARE_BYTES);
        for kind in ["hard-link", "copy"] {
            // Keep the fixture on the host volume so the hard-link case is real.
            let root = host.parent().expect("host directory").join(format!(
                "menv-first-launcher-{kind}-{}",
                next_operation_suffix()
            ));
            let alias_directory = root.join("external");
            fs::create_dir_all(&alias_directory).expect("alias directory");
            let alias = alias_directory.join(PHP_SHIM_NAME);
            if kind == "hard-link" {
                fs::hard_link(&host, &alias).expect("host hard link");
            } else {
                fs::copy(&host, &alias).expect("host copy");
            }
            let bin = root.join("bin");
            let result = ShimManager::new(&bin)
                .expect("manager")
                .activate_php(ShimTarget {
                    runtime_id: "host-alias".to_owned(),
                    executable_path: alias,
                });
            let bin_created = bin.exists();
            fs::remove_dir_all(&root).expect("remove unique fixture");
            assert!(
                matches!(result, Err(PortError::InvalidPath(_))),
                "{kind} host accepted: {result:?}"
            );
            assert!(
                !bin_created,
                "rejected host alias must not create a shim directory"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn rejects_external_hard_link_to_launcher_but_keeps_the_owned_pair() {
        let root =
            std::env::temp_dir().join(format!("menv-shim-alias-{}", next_operation_suffix()));
        let bin = root.join("bin");
        let runtime = root.join("php").join(PHP_SHIM_NAME);
        let alias = root.join("alias").join(PHP_SHIM_NAME);
        fs::create_dir_all(&bin).expect("owned directory");
        fs::create_dir_all(runtime.parent().expect("runtime parent")).expect("runtime directory");
        fs::create_dir_all(alias.parent().expect("alias parent")).expect("alias directory");
        fs::write(&runtime, b"real PHP fixture").expect("runtime");
        let shim = bin.join(PHP_SHIM_NAME);
        let record = bin.join(TARGET_RECORD_NAME);
        fs::write(&shim, b"copied MEnv launcher fixture").expect("owned launcher");
        write_target_record_file(&record, runtime.to_string_lossy().as_ref())
            .expect("owned record");
        fs::hard_link(&shim, &alias).expect("external hard link");
        let before_record = fs::read(&record).expect("record");
        let before_shim = fs::read(&shim).expect("shim");

        let result = ShimManager::new(&bin)
            .expect("manager")
            .activate_php(ShimTarget {
                runtime_id: "launcher-alias".to_owned(),
                executable_path: alias.clone(),
            });
        let after_record = fs::read(&record).expect("record after attempt");
        let after_shim = fs::read(&shim).expect("shim after attempt");
        let after_alias = fs::read(&alias).expect("external alias after attempt");
        fs::remove_dir_all(&root).expect("remove unique fixture");
        assert!(
            matches!(result, Err(PortError::InvalidPath(_))),
            "launcher alias accepted: {result:?}"
        );
        assert_eq!(after_record, before_record);
        assert_eq!(after_shim, before_shim);
        assert_eq!(after_alias, before_shim);
    }

    #[cfg(windows)]
    #[test]
    fn refuses_self_referential_shim_without_changing_the_owned_pair() {
        let root = std::env::temp_dir().join(format!(
            "cxszn-menv-shim-self-{}-{}",
            std::process::id(),
            next_operation_suffix()
        ));
        let target = root.join("runtime").join(PHP_SHIM_NAME);
        fs::create_dir_all(target.parent().expect("runtime parent")).expect("runtime directory");
        fs::write(&target, b"existing PHP fixture").expect("runtime fixture");
        let manager = ShimManager::new(root.join("bin")).expect("manager");
        manager
            .activate_php(ShimTarget {
                runtime_id: "external-php".to_owned(),
                executable_path: target,
            })
            .expect("initial activation");
        let shim = manager.bin_directory().join(PHP_SHIM_NAME);
        let record = manager.bin_directory().join(TARGET_RECORD_NAME);
        let before_record = fs::read(&record).expect("original record");
        let before_shim = fs::read(&shim).expect("original shim");

        let result = manager.activate_php(ShimTarget {
            runtime_id: "self-shim".to_owned(),
            executable_path: manager.bin_directory().join(".").join(PHP_SHIM_NAME),
        });
        // Clean only this uniquely created test fixture, including on RED.
        let after_record = fs::read(&record).expect("record after attempt");
        let after_shim = fs::read(&shim).expect("shim after attempt");
        fs::remove_dir_all(&root).expect("remove unique test fixture");
        assert!(
            matches!(result, Err(PortError::InvalidPath(_))),
            "self target result: {result:?}"
        );
        assert_eq!(after_record, before_record);
        assert_eq!(after_shim, before_shim);
    }

    #[cfg(windows)]
    #[test]
    fn replaces_an_existing_owned_shim_when_switching_versions() {
        let root =
            std::env::temp_dir().join(format!("cxszn-menv-shim-switch-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let first = root.join("php-8.4").join(PHP_SHIM_NAME);
        let second = root.join("php-8.5").join(PHP_SHIM_NAME);
        fs::create_dir_all(first.parent().expect("first parent")).expect("first directory");
        fs::create_dir_all(second.parent().expect("second parent")).expect("second directory");
        fs::write(&first, b"php-8.4").expect("first target");
        fs::write(&second, b"php-8.5").expect("second target");

        let manager = ShimManager::new(root.join("bin")).expect("shim manager");
        manager
            .activate_php(ShimTarget {
                runtime_id: "php-8.4".to_owned(),
                executable_path: first.clone(),
            })
            .expect("first activation");
        manager
            .activate_php(ShimTarget {
                runtime_id: "php-8.5".to_owned(),
                executable_path: second.clone(),
            })
            .expect("switch activation");
        manager
            .activate_php(ShimTarget {
                runtime_id: "php-8.5-again".to_owned(),
                executable_path: second.clone(),
            })
            .expect("legitimate same-volume PHP hard link can be re-enabled");

        let shim = root.join("bin").join(PHP_SHIM_NAME);
        assert_eq!(fs::read(&shim).expect("read switched shim"), b"php-8.5");
        assert_eq!(
            read_target_record(&root.join("bin").join(TARGET_RECORD_NAME))
                .expect("read target record")
                .map(|record| record.php)
                .as_deref(),
            Some(second.to_string_lossy().as_ref())
        );
        manager
            .deactivate_php(Some(second.as_path()))
            .expect("deactivate switched shim");
        assert!(!shim.exists());
        let _ = fs::remove_dir_all(&root);
    }
}
