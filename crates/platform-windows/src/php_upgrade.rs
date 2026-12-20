//! Patch upgrades use only the signed Windows catalog and managed, local PHP installations.
use crate::catalog::{create_client_php_install_spec, embedded_php_catalog};
use crate::install::{
    append_install_journal_for_plan, check_php_install_destination, install_php_upgrade,
    InstallError, PhpArtifactInstallSpec,
};
use crate::php::{
    now_iso, parse_architecture, parse_ini, parse_thread_safety, parse_version, run_probe,
};
use crate::php_extension_probe::configure_imagick;
use crate::php_extensions::{IMAGICK_DIR, IMAGICK_INI};
use crate::php_files::{
    entry_identity, exists, journal_owned, relocate_ini_value, remove_created, rewrite_ini,
    valid_id, Access,
};
use crate::php_ini::{
    extension_files, ini_hash, local_path, php_ini_path, read_ini, version_ini_path,
};
use cxszn_menv_domain::{
    Architecture, Availability, Health, Ownership, PhpExtensionMigrationAction, PhpThreadSafety,
    PhpUpgradeBinding, RuntimeFamily, RuntimeId, RuntimeIniInfo, RuntimeIniSource, RuntimeRecord,
    RuntimeSource,
};
use cxszn_menv_ports::{PhpUpgradeStore, PortError};
use std::path::{Path, PathBuf};

pub use crate::php_files::WindowsPhpFileStore as WindowsPhpUpgradeStore;

mod extensions;

const MAX_INI: u64 = 4 * 1024 * 1024;

fn invalid() -> PortError {
    PortError::InvalidPath("PHP 版本、托管目录或确认的文件已改变，请重新检查。".into())
}

fn failed(error: impl std::fmt::Display) -> PortError {
    PortError::Platform(error.to_string())
}

fn patch(version: &str) -> Result<(&str, u32), PortError> {
    let (branch, patch) = version.rsplit_once('.').ok_or_else(invalid)?;
    Ok((branch, patch.parse().map_err(|_| invalid())?))
}

struct Prepared {
    binding: PhpUpgradeBinding,
    spec: Option<PhpArtifactInstallSpec>,
    config: Config,
}

impl WindowsPhpUpgradeStore {
    fn managed<'a>(&self, runtime: &'a RuntimeRecord) -> Result<(&'a str, &'a Path), PortError> {
        let version = runtime.version.as_deref().ok_or_else(invalid)?;
        let exe = Path::new(&runtime.executable_path);
        let root = exe.parent().ok_or_else(invalid)?;
        self.layout(version, root, false)?;
        if runtime.family != RuntimeFamily::Php
            || runtime.ownership != Ownership::Managed
            || runtime.availability != Availability::Managed
            || runtime.architecture != Architecture::X64
            || runtime.thread_safety == PhpThreadSafety::Unknown
            || RuntimeId::windows_php(&local_path(exe)?).map_err(|_| invalid())? != runtime.id
            || !exe.ends_with("php.exe")
            || !exists(exe)?
            || !exe.is_file()
        {
            return Err(invalid());
        }
        Ok((version, root))
    }

    fn latest(
        &self,
        source: &RuntimeRecord,
        version: &str,
        id: &str,
    ) -> Result<(String, PhpArtifactInstallSpec), PortError> {
        let catalog = embedded_php_catalog().map_err(failed)?;
        let (branch, old_patch) = patch(version)?;
        let flavor = match source.thread_safety {
            PhpThreadSafety::Nts => "nts",
            PhpThreadSafety::Ts => "ts",
            PhpThreadSafety::Unknown => return Err(invalid()),
        };
        let latest = catalog
            .artifacts
            .iter()
            .filter(|a| {
                a.release_channel == "stable"
                    && a.lifecycle == "supported"
                    && a.arch == "x86_64"
                    && a.thread_safety == flavor
                    && !catalog.policy.revoked_artifact_ids.contains(&a.artifact_id)
            })
            .filter_map(|a| {
                let (line, number) = patch(&a.version).ok()?;
                (line == branch && number > old_patch).then_some((number, a))
            })
            .max_by_key(|(number, _)| *number)
            .filter(|(_, a)| a.artifact_id == id)
            .ok_or_else(|| failed("只能升级到签名清单中同分支、同构建的最新稳定补丁。"))?
            .1;
        let spec = create_client_php_install_spec(&catalog, id, &self.data_root, &self.client_dir)
            .map_err(failed)?;
        Ok((latest.version.clone(), spec))
    }

    fn config_source(&self, runtime: &RuntimeRecord) -> Result<Option<PathBuf>, PortError> {
        let exe = Path::new(&runtime.executable_path);
        let local = version_ini_path(exe)?;
        let legacy = php_ini_path(&self.data_root, exe)?;
        let has_legacy = exists(&legacy)?;
        if exists(&local)? {
            if has_legacy && read_ini(&local, MAX_INI)? != read_ini(&legacy, MAX_INI)? {
                return Err(failed(
                    "版本目录与旧位置的 php.ini 内容不同，请先处理配置冲突，再重试。",
                ));
            }
            return Ok(Some(local));
        }
        if has_legacy {
            return Ok(Some(legacy));
        }
        let cli = exe.with_file_name("php-cli.ini");
        if exists(&cli)? {
            return Ok(Some(cli));
        }
        if runtime.ini.path.is_some() {
            return Err(failed(
                "检测到外部或已失效的 PHP 配置。请先保存本版本的专属配置，再重试。",
            ));
        }
        Ok(None)
    }

    fn read_config(
        &self,
        source: &RuntimeRecord,
        target: Option<&RuntimeRecord>,
    ) -> Result<(Option<String>, String, String), PortError> {
        let path = self.config_source(target.unwrap_or(source))?;
        let mut identity = vec![entry_identity(
            Path::new(&source.executable_path),
            Access::Inspect,
        )?];
        if let Some(target) = target {
            identity.push(entry_identity(
                Path::new(&target.executable_path)
                    .parent()
                    .ok_or_else(invalid)?,
                Access::Inspect,
            )?);
        } else {
            let ext = Path::new(&source.executable_path).with_file_name("ext");
            if exists(&ext)? {
                identity.push(entry_identity(&ext, Access::Inspect)?);
            }
        }
        let mut text = String::new();
        if let Some(path) = &path {
            text = String::from_utf8(read_ini(path, MAX_INI)?)
                .map_err(|_| failed("升级配置需要 UTF-8 格式的 php.ini。"))?;
            identity.push(entry_identity(path, Access::Inspect)?);
            identity.push(ini_hash(text.as_bytes()));
        }
        Ok((
            path.as_deref().map(local_path).transpose()?,
            identity.join("|"),
            text,
        ))
    }

    fn prepare(
        &self,
        source: &RuntimeRecord,
        artifact_id: Option<&str>,
        target: Option<&RuntimeRecord>,
    ) -> Result<Prepared, PortError> {
        let (version, old) = self.managed(source)?;
        let (target_version, spec) = match artifact_id {
            Some(id) => {
                let (new_version, spec) = self.latest(source, version, id)?;
                (new_version, Some(spec))
            }
            None => {
                let previous = target
                    .and_then(|r| r.version.as_deref())
                    .ok_or_else(invalid)?;
                let (branch, current) = patch(version)?;
                let (other, number) = patch(previous)?;
                if branch != other || number >= current {
                    return Err(invalid());
                }
                (previous.to_owned(), None)
            }
        };
        let exe = if let Some(runtime) = target {
            let (registered, _) = self.managed(runtime)?;
            if registered != target_version || runtime.thread_safety != source.thread_safety {
                return Err(invalid());
            }
            PathBuf::from(&runtime.executable_path)
        } else {
            let spec = spec.as_ref().ok_or_else(invalid)?;
            check_php_install_destination(spec).map_err(failed)?;
            spec.managed_directory.join("php.exe")
        };
        let root = exe.parent().ok_or_else(invalid)?;
        let (config_source, config_identity, text) = self.read_config(source, target)?;
        let config = prepare_ini(
            &text,
            &local_path(old)?,
            &local_path(root)?,
            target.is_none(),
        )?;
        let extension_migrations = extensions::plan(
            target.unwrap_or(source),
            &config,
            spec.as_ref()
                .filter(|_| target.is_none())
                .map(|spec| (target_version.as_str(), spec)),
        )?;
        let binding = PhpUpgradeBinding {
            artifact_id: artifact_id.map(str::to_owned),
            source_version: version.to_owned(),
            target_version,
            target_executable: local_path(&exe)?,
            target_exists: target.is_some(),
            config_source,
            config_identity,
            extensions: config.names(),
            external_extensions: config.external.clone(),
            extension_migrations,
        };
        Ok(Prepared {
            binding,
            spec,
            config,
        })
    }

    // Only objects created by this call qualify for rollback. Never delete a replacement by path.
    fn finish_new(
        &self,
        source: &RuntimeRecord,
        binding: &PhpUpgradeBinding,
        expected: &str,
        ini_bytes: &[u8],
        verify: impl FnOnce(&Path, &Config) -> Result<RuntimeRecord, PortError>,
        commit: &mut dyn FnMut(RuntimeRecord) -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        let exe = Path::new(&binding.target_executable);
        let root = exe.parent().ok_or_else(invalid)?;
        let result = (|| {
            let ini = version_ini_path(exe)?;
            if entry_identity(root, Access::Inspect)? != expected
                || read_ini(&ini, MAX_INI)? != ini_bytes
            {
                return Err(invalid());
            }
            let path = local_path(root)?;
            let text = std::str::from_utf8(ini_bytes).map_err(|_| invalid())?;
            let config = prepare_ini(text, &path, &path, false)?;
            if config.names() != binding.extensions || !config.blocked.is_empty() {
                return Err(invalid());
            }
            let record = verify(&ini, &config)?;
            let (path, identity, source_text) = self.read_config(source, None)?;
            let source_root = Path::new(&source.executable_path)
                .parent()
                .ok_or_else(invalid)?;
            check_dependencies(&source_text, &local_path(source_root)?, &local_path(root)?)?;
            if path != binding.config_source
                || identity != binding.config_identity
                || entry_identity(root, Access::Inspect)? != expected
                || read_ini(&ini, MAX_INI)? != ini_bytes
                || exists(&php_ini_path(&self.data_root, exe)?)?
            {
                return Err(invalid());
            }
            let _verified_source = extensions::lock_migrations(source, binding)?;
            commit(record)
        })();
        if let Err(error) = result {
            if remove_created(root, Some(expected)).is_err() {
                return Err(failed(format!(
                    "升级失败，目标文件已改变或被占用，请检查保留的版本目录和专属配置。{error}"
                )));
            }
            return Err(error);
        }
        Ok(())
    }
}

impl PhpUpgradeStore for WindowsPhpUpgradeStore {
    fn has_install_journal(&self, runtime: &RuntimeRecord) -> Result<bool, PortError> {
        let (version, root) = self.managed(runtime)?;
        journal_owned(&self.journal(version), root, version)
    }

    fn inspect(
        &self,
        source: &RuntimeRecord,
        artifact_id: Option<&str>,
        target: Option<&RuntimeRecord>,
    ) -> Result<PhpUpgradeBinding, PortError> {
        Ok(self.prepare(source, artifact_id, target)?.binding)
    }

    fn apply(
        &self,
        source: &RuntimeRecord,
        target: Option<&RuntimeRecord>,
        binding: &PhpUpgradeBinding,
        plan_id: &str,
        commit: &mut dyn FnMut(RuntimeRecord) -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        let prepared = self.prepare(source, binding.artifact_id.as_deref(), target)?;
        if !valid_id(plan_id) || &prepared.binding != binding {
            return Err(invalid());
        }
        let config = prepared.config;
        if let Some(blocked) = binding
            .extension_migrations
            .iter()
            .find(|item| item.action == PhpExtensionMigrationAction::Block)
        {
            return Err(failed(&blocked.reason));
        }
        if let Some(target) = target {
            let ini = binding.config_source.as_deref().map(Path::new);
            let mut record = verify(binding, &source.thread_safety, ini, &config)?;
            record.first_seen_at.clone_from(&target.first_seen_at);
            if self.inspect(source, binding.artifact_id.as_deref(), Some(target))? != *binding {
                return Err(invalid());
            }
            return commit(record);
        }
        let spec = prepared.spec.ok_or_else(invalid)?;
        let inherited = binding.config_source.as_ref().map(|_| config.text.as_str());
        let (identity, ini) = install_php_upgrade(&spec, plan_id, inherited, |stage| {
            extensions::stage(stage, binding, &source.thread_safety)
                .map_err(|error| InstallError::Filesystem(error.to_string()))
        })
        .map_err(failed)?;
        let result = self.finish_new(
            source,
            binding,
            &identity,
            &ini,
            |ini, config| verify(binding, &source.thread_safety, Some(ini), config),
            commit,
        );
        if result.is_err() {
            append_install_journal_for_plan(
                &spec,
                "failed",
                Some("PHP_UPGRADE_FAILED"),
                Some(plan_id),
            )
            .map_err(failed)?;
        }
        result
    }
}

#[derive(Default)]
struct Config {
    text: String,
    modules: Vec<(String, bool)>,
    external: Vec<String>,
    blocked: Vec<String>,
}

impl Config {
    fn names(&self) -> Vec<String> {
        let mut names = self
            .modules
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        names.sort();
        names.dedup();
        names
    }
}

/// Name hint only. This never proves ownership or authorizes a DLL copy.
pub fn bundled(name: &str) -> bool {
    matches!(
        name,
        "bz2"
            | "com_dotnet"
            | "curl"
            | "dba"
            | "dl_test"
            | "enchant"
            | "exif"
            | "ffi"
            | "fileinfo"
            | "ftp"
            | "gd"
            | "gettext"
            | "gmp"
            | "imap"
            | "intl"
            | "ldap"
            | "mbstring"
            | "mysqli"
            | "oci8_19"
            | "odbc"
            | "opcache"
            | "openssl"
            | "pdo_firebird"
            | "pdo_mysql"
            | "pdo_oci"
            | "pdo_odbc"
            | "pdo_pgsql"
            | "pdo_sqlite"
            | "pgsql"
            | "shmop"
            | "snmp"
            | "soap"
            | "sockets"
            | "sodium"
            | "sqlite3"
            | "sysvshm"
            | "tidy"
            | "xsl"
            | "zend_test"
            | "zip"
    )
}

fn check_dependencies(text: &str, old: &str, new: &str) -> Result<String, PortError> {
    let mut status = Ok(());
    let relocated = rewrite_ini(text, |key, raw| {
        let key = key.to_ascii_lowercase();
        if matches!(
            key.as_str(),
            "extension" | "zend_extension" | "extension_dir"
        ) {
            return None;
        }
        relocate_ini_value(&key, raw?, old, new, |from, to| {
            let relative = from[old.len()..].trim_matches('\\');
            if status.is_err()
                // An include path can resolve user scripts even at the installation root.
                || (key != "include_path"
                    && (relative.is_empty() || relative.eq_ignore_ascii_case("ext")))
            {
                return;
            }
            status = (|| {
                if from != to {
                    let path = Path::new(from.trim_end_matches('\\'));
                    local_path(path)?;
                    if !exists(path)? || exists(Path::new(to.trim_end_matches('\\')))? {
                        return Ok(());
                    }
                }
                Err(failed(format!("php.ini 的 {key} 依赖旧安装目录中的自定义文件或目录。请先将依赖移到共享目录并更新配置，再升级。")))
            })();
        })
    });
    status.map(|()| relocated)
}

fn quote_ini_path(path: &str) -> String {
    format!("\"{}\"", path.replace("\\$", "\\\\$").replace('$', "\\$"))
}

fn imagick_ini_value(path: &str) -> String {
    if path.is_ascii() {
        quote_ini_path(path)
    } else {
        format!("\"{IMAGICK_INI}\"")
    }
}

fn prepare_ini(text: &str, old: &str, new: &str, inherit: bool) -> Result<Config, PortError> {
    let mut config = Config::default();
    let relocated = if inherit {
        check_dependencies(text, old, new)?
    } else {
        text.to_owned()
    };
    let source = if inherit { old } else { new };
    let ext = format!(r"{source}\ext");
    let imagick = format!(r"ext\{IMAGICK_DIR}\php_imagick.dll");
    let source_imagick = format!(r"{source}\{imagick}");
    let quoted = quote_ini_path(&format!(r"{new}\ext"));
    let mut has_dir = false;
    let mut custom_dir = false;
    let mut imagick_is_relative = false;
    let mut malformed = false;
    config.text = rewrite_ini(&relocated, |key, raw| {
        let key = key.to_ascii_lowercase();
        if !matches!(
            key.as_str(),
            "extension_dir" | "extension" | "zend_extension"
        ) {
            return None;
        }
        let Some(raw) = raw else {
            malformed = true;
            return None;
        };
        let value = if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
            raw[1..raw.len() - 1]
                .replace("\\\\", "\\")
                .replace("\\$", "$")
        } else if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
            raw[1..raw.len() - 1].to_owned()
        } else {
            raw.to_owned()
        }
        .replace('/', "\\");
        if key == "extension_dir" {
            has_dir = true;
            let dir = value.trim_end_matches('\\');
            custom_dir = !matches!(dir.to_ascii_lowercase().as_str(), "" | "ext" | r".\ext")
                && !dir.eq_ignore_ascii_case(&ext);
            return (inherit && !custom_dir).then(|| quoted.clone());
        }
        let file = Path::new(&value);
        let lower = file
            .file_name()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let name = lower.strip_prefix("php_").unwrap_or(&lower);
        let name = name.strip_suffix(".dll").unwrap_or(name);
        if name.is_empty()
            || name.starts_with('.')
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            malformed = true;
            return None;
        }
        let dll = format!("php_{name}.dll");
        let managed_variable = key == "extension"
            && raw.strip_prefix('"').and_then(|v| v.strip_suffix('"')) == Some(IMAGICK_INI);
        let outside = if raw.contains("${") && raw != quote_ini_path(&value) {
            !managed_variable
        } else if name == "imagick" {
            let relative = value
                .strip_prefix(r".\")
                .unwrap_or(&value)
                .eq_ignore_ascii_case(&imagick);
            imagick_is_relative |= relative;
            !relative && !value.eq_ignore_ascii_case(&source_imagick)
        } else {
            !value.eq_ignore_ascii_case(name)
                && !value.eq_ignore_ascii_case(&dll)
                && !value.eq_ignore_ascii_case(&format!(r"{ext}\{dll}"))
        };
        if outside {
            config.blocked.push(name.to_owned());
        }
        if outside || !bundled(name) {
            config.external.push(name.to_owned());
        }
        config
            .modules
            .push((name.to_owned(), key == "zend_extension"));
        if !inherit || outside {
            None
        } else if name == "imagick" {
            Some(imagick_ini_value(&format!(r"{new}\{imagick}")))
        } else {
            relocate_ini_value(&key, raw, old, new, |_, _| {})
        }
    });
    if custom_dir {
        let names = config.names();
        config.blocked.extend(
            names
                .into_iter()
                .filter(|name| name != "imagick" || imagick_is_relative),
        );
        config.external.extend(config.blocked.iter().cloned());
    } else if inherit && !has_dir && !config.modules.is_empty() {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let pos = if text.starts_with('\u{feff}') { 3 } else { 0 };
        config
            .text
            .insert_str(pos, &format!("extension_dir = {quoted}{eol}"));
    }
    config.external.sort();
    config.external.dedup();
    if malformed || config.text.contains('\0') || config.text.len() as u64 > MAX_INI {
        return Err(failed("php.ini 包含无效的扩展声明、NUL 字符或超出 4 MiB。"));
    }
    Ok(config)
}

fn probe(exe: &Path, args: &[&str], imagick: bool) -> Result<String, PortError> {
    let mut command = crate::console::background_command(exe);
    let system = std::env::var_os("SystemRoot").ok_or_else(invalid)?;
    command
        .current_dir(exe.parent().ok_or_else(invalid)?)
        .env_clear()
        .env("SystemRoot", &system)
        .env("PATH", Path::new(&system).join("System32"))
        .arg("-n")
        .args(args);
    if imagick {
        configure_imagick(&mut command, exe)?;
    }
    let output = run_probe(&mut command)?;
    if !output.status.success() || !output.stderr.is_empty() || output.stdout.len() > 64 * 1024 {
        return Err(failed("目标 PHP 健康检查失败，已保留原环境。"));
    }
    String::from_utf8(output.stdout).map_err(|_| invalid())
}

fn verify(
    binding: &PhpUpgradeBinding,
    flavor: &PhpThreadSafety,
    ini: Option<&Path>,
    config: &Config,
) -> Result<RuntimeRecord, PortError> {
    let exe = Path::new(&binding.target_executable);
    let root = exe.parent().ok_or_else(invalid)?;
    let mut record = target_record(root, &binding.target_version, flavor)?;
    let _verified = extensions::lock_migrations(&record, binding)?;
    let ext = root.join("ext");
    let dlls = extension_files(&ext)?;
    let mut options = vec![format!("extension_dir={}", local_path(&ext)?)];
    let mut imagick = false;
    for (name, zend) in &config.modules {
        let dll = format!("php_{name}.dll");
        let value = if name == "imagick" {
            if *zend
                || !binding.extension_migrations.iter().any(|item| {
                    item.dll_name == dll
                        && item.artifact_id.is_some()
                        && item.enabled
                        && matches!(
                            item.action,
                            PhpExtensionMigrationAction::Migrate
                                | PhpExtensionMigrationAction::ReuseTarget
                        )
                })
            {
                return Err(invalid());
            }
            imagick = true;
            imagick_ini_value(&local_path(&ext.join(IMAGICK_DIR).join(&dll))?)
        } else if dlls.iter().any(|file| file.eq_ignore_ascii_case(&dll)) {
            dll
        } else {
            return Err(failed(format!(
                "目标 PHP 缺少兼容扩展 {name}，已保留原环境。"
            )));
        };
        options.push(format!(
            "{}extension={value}",
            if *zend { "zend_" } else { "" }
        ));
    }
    let version = probe(exe, &["-v"], false)?;
    if parse_version(&version).as_deref() != Some(&binding.target_version)
        || parse_architecture(&version) != Architecture::X64
        || parse_thread_safety(&version) != *flavor
        || parse_ini(&probe(exe, &["--ini"], false)?, "").source != RuntimeIniSource::None
    {
        return Err(failed("目标 PHP 实际版本、构建或隔离配置检查失败。"));
    }
    // Never execute the configuration itself: preload, logging and external DLLs may have side effects.
    let mut ini_info = RuntimeIniInfo {
        source: RuntimeIniSource::None,
        path: None,
    };
    if let Some(path) = ini {
        if read_ini(path, MAX_INI)? != config.text.as_bytes() {
            return Err(invalid());
        }
        let path = local_path(path)?;
        let result = probe(
            exe,
            &[
                "-r",
                "exit(parse_ini_file($argv[1],true,INI_SCANNER_RAW)===false?1:0);",
                "--",
                &path,
            ],
            false,
        );
        if !result.is_ok_and(|stdout| stdout.is_empty()) {
            return Err(failed("目标 PHP 无法解析 php.ini，已保留原环境。"));
        }
        ini_info = RuntimeIniInfo {
            source: RuntimeIniSource::Explicit,
            path: Some(path),
        };
    }
    let mut args: Vec<_> = options
        .iter()
        .flat_map(|option| ["-d", option.as_str()])
        .collect();
    args.push("-m");
    let modules = probe(exe, &args, imagick);
    if !modules.is_ok_and(|text| modules_loaded(&text, &binding.extensions)) {
        return Err(failed(format!(
            "目标 PHP 无法正常加载扩展（{}），已保留原环境。",
            binding.extensions.join("、")
        )));
    }
    record.health = Health::Healthy;
    record.ini = ini_info;
    record.first_seen_at = now_iso();
    record.last_checked_at.clone_from(&record.first_seen_at);
    Ok(record)
}

fn target_record(
    root: &Path,
    version: &str,
    flavor: &PhpThreadSafety,
) -> Result<RuntimeRecord, PortError> {
    let executable = local_path(&root.join("php.exe"))?;
    let mut record = RuntimeRecord::discovered(
        RuntimeId::windows_php(&executable).map_err(|_| invalid())?,
        RuntimeFamily::Php,
        version,
        Architecture::X64,
        executable,
        RuntimeSource::ManagedCatalog,
    );
    record.root_path = local_path(root)?;
    record.thread_safety = flavor.clone();
    Ok(record)
}

fn modules_loaded(output: &str, expected: &[String]) -> bool {
    let mut lines = output.lines().map(str::trim);
    lines.next() == Some("[PHP Modules]")
        && lines.clone().any(|line| line == "[Zend Modules]")
        && !output.contains("Warning:")
        && expected.iter().all(|name| {
            lines.clone().any(|line| {
                line.eq_ignore_ascii_case(name)
                    || (name == "opcache" && line.eq_ignore_ascii_case("Zend OPcache"))
                    || (name
                        .strip_prefix("xdebug-")
                        .is_some_and(|version| version.starts_with(|c: char| c.is_ascii_digit()))
                        && line.eq_ignore_ascii_case("Xdebug"))
                    || (name.starts_with("oci8_") && line.eq_ignore_ascii_case("oci8"))
            })
        })
}

#[cfg(test)]
#[path = "php_upgrade_tests.rs"]
mod tests;
