//! Only the signed catalog names installable DLLs. An adjacent receipt travels
//! with a migrated PHP and never authorizes a write without matching DLL bytes.
use crate::php_extension_catalog::{
    compare_extension_versions, download_imagick_bundle, download_php_extension,
    list_php_extensions, PhpExtensionArtifact as Artifact,
};
use crate::php_extension_probe::{probe, probe_dll, ExtensionProbe};
use crate::php_files::{exists, open_entry, rewrite_ini, sibling, valid_id, Access};
use crate::php_ini::{
    ensure_no_reparse, ini_hash, local_path, php_ini_path, read_ini, version_ini_path,
};
use cxszn_menv_domain::{
    Architecture, Availability, Ownership, PhpExtensionAction, PhpExtensionBinding, PhpSite,
    PhpThreadSafety, RuntimeFamily, RuntimeId, RuntimeRecord,
};
use cxszn_menv_ports::{PhpExtensionStore, PhpUpgradeStore, PortError};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub use crate::php_files::WindowsPhpFileStore as WindowsPhpExtensionStore;
mod imagick;
pub(crate) mod publication;
use publication::read_lock as lock_extension_file;
use publication::{file_proof, replace_files, FileProof};

pub(crate) const IMAGICK_DIR: &str = "menv-imagick";
pub(crate) const IMAGICK_INI: &str = r"${MENV_IMAGICK_DIR}\php_imagick.dll";
const IMAGICK_DLL: &str = "php_imagick.dll";

pub(crate) fn imagick_root_count(artifact: &Artifact) -> u32 {
    artifact
        .runtime_files
        .iter()
        .filter(|file| imagick::core(&file.name))
        .count() as u32
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionOption {
    pub name: String,
    pub file_name: String,
    pub installed: Option<String>,
    pub installed_artifact_id: Option<String>,
    pub available: Option<String>,
    pub artifact_id: Option<String>,
    pub can_upgrade: bool,
    pub reason: Option<String>,
}

fn failed(error: impl std::fmt::Display) -> PortError {
    PortError::Platform(error.to_string())
}

fn changed() -> PortError {
    failed("PHP 构建或扩展文件已变化，请刷新后重新确认。")
}

fn files(directory: &Path, dll: &str) -> [PathBuf; 2] {
    let path = if dll == IMAGICK_DLL {
        directory.join(IMAGICK_DIR).join(dll)
    } else {
        directory.join(dll)
    };
    let receipt = path.with_file_name(format!(".{dll}.menv"));
    [path, receipt]
}

const NAMES: [&str; 8] = [
    "redis",
    "xdebug",
    "igbinary",
    "apcu",
    "mongodb",
    "imagick",
    "memcached",
    "yaml",
];

fn executable(runtime: &RuntimeRecord) -> Result<&Path, PortError> {
    let exe = Path::new(&runtime.executable_path);
    if runtime.family != RuntimeFamily::Php
        || RuntimeId::windows_php(&local_path(exe)?).map_err(|_| changed())? != runtime.id
    {
        return Err(changed());
    }
    version_ini_path(exe)?;
    Ok(exe)
}

fn same_build(runtime: &RuntimeRecord, build: &ExtensionProbe) -> bool {
    runtime.version.as_ref() == Some(&build.version)
        && runtime.architecture == build.architecture
        && runtime.thread_safety == build.thread_safety
}

fn compatible(build: &ExtensionProbe, artifact: &Artifact) -> bool {
    let flavor = match build.thread_safety {
        PhpThreadSafety::Nts => "nts",
        PhpThreadSafety::Ts => "ts",
        PhpThreadSafety::Unknown => return false,
    };
    let compiler = build.extension_build.rsplit(',').next().unwrap_or_default();
    build.architecture == Architecture::X64
        && artifact.matches(&build.version, flavor, "x64", compiler)
        && build.extension_build == artifact.extension_build
        && (!artifact.zend_extension
            || build.zend_extension_build == artifact.extension_build.replacen("API", "API4", 1))
}

fn isolated(runtime: &RuntimeRecord) -> Result<ExtensionProbe, PortError> {
    let build = probe(executable(runtime)?, None)?;
    if !same_build(runtime, &build)
        || build.had_startup_diagnostics
        || build.extension_build.is_empty()
    {
        return Err(changed());
    }
    Ok(build)
}

struct Owned<'a> {
    artifact: &'a Artifact,
    proof: Proof,
}

enum Proof {
    Pair([FileProof; 2]),
    Imagick(String),
}

fn inspect_local<'a>(
    paths: &[PathBuf; 2],
    catalog: &'a [Artifact],
) -> Result<Option<Owned<'a>>, PortError> {
    let [dll, receipt] = paths;
    let directory = dll.parent().unwrap();
    let private = dll.file_name().unwrap() == IMAGICK_DLL;
    if private && !imagick::present(directory)? {
        return Ok(None);
    }
    let present = [exists(dll)?, exists(receipt)?];
    if !private && directory.is_dir() {
        // Case-sensitive Windows directories can contain two names which PHP treats as one.
        let mut counts = [0, 0];
        for item in fs::read_dir(directory).map_err(failed)? {
            let file = item.map_err(failed)?.file_name();
            for (index, path) in paths.iter().enumerate() {
                if file.eq_ignore_ascii_case(path.file_name().unwrap()) {
                    counts[index] += 1;
                }
            }
        }
        if counts != present.map(usize::from) {
            return Err(changed());
        }
    }
    if !private && present == [false, false] {
        return Ok(None);
    }
    let unknown = || failed("同名 DLL 或安装记录不属于 MEnv，或文件已改变，已保留原件。");
    if present != [true, true] {
        return Err(unknown());
    }
    let receipt_proof = file_proof(receipt, 512).map_err(|_| unknown())?;
    let artifact = catalog
        .iter()
        .find(|a| {
            dll.file_name().unwrap().eq_ignore_ascii_case(&a.dll_name)
                && ini_hash(a.artifact_id.as_bytes()) == receipt_proof.sha256
        })
        .ok_or_else(unknown)?;
    if private {
        let (_, id) = imagick::verify(directory, artifact, false).map_err(|_| unknown())?;
        return Ok(Some(Owned {
            artifact,
            proof: Proof::Imagick(id),
        }));
    }
    let dll_proof = file_proof(dll, artifact.dll_size_bytes).map_err(|_| unknown())?;
    if dll_proof.size != artifact.dll_size_bytes || dll_proof.sha256 != artifact.dll_sha256 {
        return Err(unknown());
    }
    Ok(Some(Owned {
        artifact,
        proof: Proof::Pair([dll_proof, receipt_proof]),
    }))
}

pub(crate) fn lock_installed_extension(
    ext: &Path,
    artifact_id: &str,
) -> Result<Vec<fs::File>, PortError> {
    let catalog = list_php_extensions()?;
    let artifact = catalog
        .iter()
        .find(|a| a.artifact_id == artifact_id)
        .ok_or_else(changed)?;
    lock_artifact(ext, artifact)
}

fn lock_artifact(ext: &Path, artifact: &Artifact) -> Result<Vec<fs::File>, PortError> {
    let paths = files(ext, &artifact.dll_name);
    if artifact.name == "imagick" {
        let directory = paths[0].parent().unwrap();
        if !imagick::present(directory)? {
            return Err(changed());
        }
        let guard = publication::lock_dir(directory, false)?;
        let (locks, _) = imagick::verify(directory, artifact, false)?;
        return Ok(locks
            .into_iter()
            .map(|(_, file)| file)
            .chain([guard])
            .collect());
    }
    let locks = vec![
        lock_extension_file(&paths[0])?,
        lock_extension_file(&paths[1])?,
    ];
    if inspect_local(&paths, std::slice::from_ref(artifact))?.is_none() {
        return Err(changed());
    }
    Ok(locks)
}

pub(crate) fn verified_imagick_directory(executable: &Path) -> Result<Option<PathBuf>, PortError> {
    let ext = executable.with_file_name("ext");
    let directory = ext.join(IMAGICK_DIR);
    if !exists(&directory)? {
        return Ok(None);
    }
    let paths = files(&ext, IMAGICK_DLL);
    inspect_local(
        &paths,
        &crate::php_extension_catalog::pinned_imagick_files()?,
    )?
    .ok_or_else(changed)?;
    Ok(Some(directory))
}

fn dependencies(exe: &Path, name: &str) -> Result<(), PortError> {
    if name == "mongodb" {
        for file in ["libcrypto-3-x64.dll", "libssl-3-x64.dll"] {
            let path = exe.with_file_name(file);
            if !exists(&path)? || !path.is_file() {
                return Err(failed(format!("当前 PHP 目录缺少 MongoDB 依赖 {file}。")));
            }
        }
    }
    Ok(())
}

pub fn extension_options(
    runtime: &RuntimeRecord,
    build: &ExtensionProbe,
) -> Result<Vec<ExtensionOption>, PortError> {
    let exe = executable(runtime)?;
    let directory = exe.with_file_name("ext");
    let catalog = list_php_extensions()?;
    let mut options = Vec::new();
    for name in NAMES {
        let file_name = format!("php_{name}.dll");
        let paths = files(&directory, &file_name);
        let local = inspect_local(&paths, &catalog);
        let installed = local
            .as_ref()
            .ok()
            .and_then(|local| local.as_ref())
            .map(|o| o.artifact);
        let available = catalog
            .iter()
            .find(|a| a.name == name && compatible(build, a));
        let message = |error: &PortError| match error {
            PortError::Platform(text) | PortError::InvalidPath(text) => text.clone(),
            error => error.to_string(),
        };
        let reason = if let Err(error) = &local {
            Some(message(error))
        } else if !matches!(
            (&runtime.ownership, &runtime.availability),
            (Ownership::Managed, Availability::Managed) | (Ownership::Manual, Availability::Manual)
        ) {
            Some("请先登记此 PHP。".into())
        } else if build.modules.contains_key(name) {
            Some("当前 PHP 已内置此扩展。".into())
        } else if build.had_startup_diagnostics || !same_build(runtime, build) {
            Some("PHP 构建与登记信息不一致，请重新扫描。".into())
        } else if !directory.is_dir() {
            Some("未找到当前 PHP 的 ext 目录。".into())
        } else if installed.is_some_and(|a| !compatible(build, a)) {
            Some("现有扩展与当前 PHP 构建不兼容。".into())
        } else if name == "memcached" && available.is_none() {
            Some("此扩展需要额外运行库，当前不提供一键安装。已安装的外部文件会保留。".into())
        } else if available.is_none() {
            Some("签名清单中没有适配此 PHP 构建的扩展包。".into())
        } else {
            dependencies(exe, name).as_ref().err().map(message)
        };
        options.push(ExtensionOption {
            name: name.into(),
            file_name,
            installed: installed.map(|a| a.version.clone()),
            installed_artifact_id: installed.map(|a| a.artifact_id.clone()),
            available: available.map(|a| a.version.clone()),
            artifact_id: available
                .filter(|_| reason.is_none())
                .map(|a| a.artifact_id.clone()),
            can_upgrade: reason.is_none()
                && installed.zip(available).is_some_and(|(old, new)| {
                    compare_extension_versions(&new.version, &old.version).is_gt()
                }),
            reason,
        });
    }
    Ok(options)
}

pub fn managed_extensions(runtime: &RuntimeRecord) -> Result<Vec<Artifact>, PortError> {
    let exe = executable(runtime)?;
    let directory = exe.with_file_name("ext");
    if !exists(&directory)? {
        return Ok(Vec::new());
    }
    let mut owned = Vec::new();
    let mut catalog = None;
    for name in NAMES {
        let paths = files(&directory, &format!("php_{name}.dll"));
        if name == "imagick" && !matches!(imagick::present(paths[0].parent().unwrap()), Ok(true)) {
            continue;
        }
        if !matches!(fs::symlink_metadata(&paths[1]), Ok(meta) if meta.is_file()) {
            continue;
        }
        if catalog.is_none() {
            catalog = Some(list_php_extensions()?);
        }
        if let Ok(Some(local)) = inspect_local(&paths, catalog.as_ref().unwrap()) {
            owned.push(local.artifact.clone());
        }
    }
    if !owned.is_empty() {
        let build = isolated(runtime)?;
        owned.retain(|a| compatible(&build, a));
    }
    Ok(owned)
}

fn check_load(runtime: &RuntimeRecord, artifact: &Artifact) -> Result<(), PortError> {
    let exe = executable(runtime)?;
    let paths = files(&exe.with_file_name("ext"), &artifact.dll_name);
    let build = probe_dll(
        exe,
        paths[0].parent().unwrap(),
        &artifact.dll_name,
        artifact.zend_extension,
    )?;
    if build.had_startup_diagnostics
        || !same_build(runtime, &build)
        || !compatible(&build, artifact)
        || build.modules.get(&artifact.name) != Some(&artifact.version)
    {
        return Err(failed(format!(
            "{} 未通过独立加载和版本检查，请检查扩展依赖。",
            artifact.name
        )));
    }
    Ok(())
}

fn download(artifact: &Artifact) -> Result<Vec<(String, Vec<u8>)>, PortError> {
    if artifact.name == "imagick" {
        return download_imagick_bundle(artifact);
    }
    Ok(vec![(
        artifact.dll_name.clone(),
        download_php_extension(artifact)?,
    )])
}

fn replace_extension(
    paths: &[PathBuf; 2],
    plan: &str,
    artifact: &Artifact,
    previous: Option<&Owned<'_>>,
    next: Option<&[(String, Vec<u8>)]>,
    verify_and_commit: impl FnOnce() -> Result<(), PortError>,
) -> Result<(), PortError> {
    if artifact.name == "imagick" {
        return imagick::replace(
            paths[0].parent().unwrap(),
            plan,
            artifact,
            previous,
            next,
            verify_and_commit,
        );
    }
    let proof = match previous.map(|old| &old.proof) {
        Some(Proof::Pair(pair)) => Some(pair),
        Some(_) => return Err(changed()),
        None => None,
    };
    let bytes = next.map(|files| [files[0].1.as_slice(), artifact.artifact_id.as_bytes()]);
    replace_files(paths, plan, proof, bytes, verify_and_commit)
}

/// The installer owns the entire new staging directory and rolls it back on any error.
pub(crate) fn install_for_upgrade(
    runtime: &RuntimeRecord,
    artifact_ids: &[String],
) -> Result<(), PortError> {
    if artifact_ids.is_empty() {
        return Ok(());
    }
    if runtime.ownership != Ownership::Managed || runtime.availability != Availability::Managed {
        return Err(changed());
    }
    let exe = executable(runtime)?;
    let _target = publication::lock_target(exe)?;
    let build = isolated(runtime)?;
    let directory = exe.with_file_name("ext");
    let catalog = list_php_extensions()?;
    for id in artifact_ids {
        let artifact = catalog
            .iter()
            .find(|a| a.artifact_id == *id && compatible(&build, a))
            .ok_or_else(changed)?;
        dependencies(exe, &artifact.name)?;
        let paths = files(&directory, &artifact.dll_name);
        if inspect_local(&paths, &catalog)?.is_some() {
            return Err(changed());
        }
        let bytes = download(artifact)?;
        replace_extension(&paths, "upgrade", artifact, None, Some(&bytes), || {
            check_load(runtime, artifact)
        })?;
    }
    Ok(())
}

fn references(text: &str, name: &str) -> bool {
    let mut used = false;
    rewrite_ini(text, |key, value| {
        if key.eq_ignore_ascii_case("extension") || key.eq_ignore_ascii_case("zend_extension") {
            let raw = value.unwrap_or("").trim_matches(['\'', '"']).trim();
            let file = raw
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let module = file.strip_prefix("php_").unwrap_or(&file);
            used |= raw.is_empty()
                || (raw.contains("${") && raw != IMAGICK_INI)
                || module.strip_suffix(".dll").unwrap_or(module) == name;
        }
        None
    });
    used
}

fn check_unused(
    data_root: &Path,
    runtime: &RuntimeRecord,
    sites: &[PhpSite],
    name: &str,
) -> Result<(), PortError> {
    let exe = executable(runtime)?;
    let read = |path: &Path| {
        let bytes = read_ini(path, 4 * 1024 * 1024)?;
        String::from_utf8(bytes).map_err(|_| failed("无法核对扩展引用，请检查配置文件编码。"))
    };
    let mut versions = vec![version_ini_path(exe)?, exe.with_file_name("php-cli.ini")];
    if runtime.ownership == Ownership::Managed {
        versions.push(php_ini_path(data_root, exe)?);
    }
    for path in versions {
        if exists(&path)? && references(&read(&path)?, name) {
            return Err(failed(format!(
                "请先在 {} 中停用 {name}，再卸载。",
                path.display()
            )));
        }
    }
    for site in sites.iter().filter(|s| !s.binding_removed) {
        let Some(project) = site.project.as_ref().filter(|p| p.ini_mode == "custom") else {
            continue;
        };
        let path = Path::new(project.ini_path.as_deref().ok_or_else(changed)?);
        let normalized = local_path(path)?;
        let drive = unsafe {
            windows::Win32::Storage::FileSystem::GetDriveTypeW(&windows::core::HSTRING::from(
                &normalized[..3],
            ))
        };
        if !matches!(drive, 2 | 3 | 5 | 6)
            || !path
                .extension()
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case("ini"))
        {
            return Err(failed("无法核对网站独立配置，请检查本机 .ini 路径。"));
        }
        if !exists(path)? {
            continue;
        }
        let text = read(path)?;
        if references(&text, name)
            && (site.runtime_id == runtime.id
                || text
                    .replace('/', "\\")
                    .to_lowercase()
                    .contains(&local_path(&exe.with_file_name("ext"))?.to_lowercase()))
        {
            return Err(failed(format!(
                "网站「{}」的独立配置仍在使用 {name}，请先停用。",
                site.name
            )));
        }
    }
    Ok(())
}

struct Prepared<'a> {
    binding: PhpExtensionBinding,
    artifact: &'a Artifact,
    previous: Option<Owned<'a>>,
}

impl WindowsPhpExtensionStore {
    fn prepare_extension<'a>(
        &self,
        runtime: &RuntimeRecord,
        sites: &[PhpSite],
        action: PhpExtensionAction,
        id: &str,
        catalog: &'a [Artifact],
    ) -> Result<Prepared<'a>, PortError> {
        let exe = executable(runtime)?;
        let root = exe.parent().ok_or_else(changed)?;
        let manual = match (&runtime.ownership, &runtime.availability) {
            (Ownership::Managed, Availability::Managed) => {
                self.layout(runtime.version.as_deref().ok_or_else(changed)?, root, false)?;
                false
            }
            (Ownership::Manual, Availability::Manual) => true,
            _ => return Err(failed("此 PHP 尚未登记，不能修改扩展文件。")),
        };
        let artifact = catalog
            .iter()
            .find(|a| a.artifact_id == id)
            .ok_or_else(|| failed("在有效签名清单中找不到此扩展包。"))?;
        let directory = root.join("ext");
        ensure_no_reparse(&directory, false)?;
        if !directory.is_dir() {
            return Err(changed());
        }
        let paths = files(&directory, &artifact.dll_name);
        let previous = inspect_local(&paths, catalog)?;
        match (action, &previous) {
            (PhpExtensionAction::Install, None) => {}
            (PhpExtensionAction::Upgrade, Some(old))
                if compare_extension_versions(&artifact.version, &old.artifact.version).is_gt() => {
            }
            (PhpExtensionAction::Uninstall, Some(old)) if old.artifact == artifact => {
                check_unused(&self.data_root, runtime, sites, &artifact.name)?;
            }
            _ => {
                return Err(failed(
                    "安装状态不符，只可新装、升级至更高版本或卸载 MEnv 已验证的扩展。",
                ))
            }
        }
        let build = isolated(runtime)?;
        if !compatible(&build, artifact)
            || previous
                .as_ref()
                .is_some_and(|old| !compatible(&build, old.artifact))
            || build.modules.contains_key(&artifact.name)
        {
            return Err(failed("扩展与当前 PHP 构建不兼容，或已由 PHP 内置。"));
        }
        let uninstall = action == PhpExtensionAction::Uninstall;
        if !uninstall {
            dependencies(exe, &artifact.name)?;
        }
        let mut ids = vec![
            open_entry(exe, Access::Inspect)?.1,
            open_entry(&directory, Access::Inspect)?.1,
        ];
        if artifact.name == "imagick" {
            ids.push(open_entry(root, Access::Inspect)?.1);
        }
        if let Some(old) = &previous {
            match &old.proof {
                Proof::Pair(pair) => ids.extend(pair.iter().map(|p| p.id.clone())),
                Proof::Imagick(id) => ids.push(id.clone()),
            }
            ids.push(old.artifact.artifact_id.clone());
        }
        let binding = PhpExtensionBinding {
            action,
            artifact_id: id.into(),
            name: artifact.name.clone(),
            version: artifact.version.clone(),
            previous_version: previous.as_ref().map(|p| p.artifact.version.clone()),
            dll_path: local_path(&paths[0])?,
            php_build: build.extension_build,
            source_identity: ids.join("|"),
            sha256: artifact.dll_sha256.clone(),
            runtime_file_count: (artifact.name == "imagick")
                .then_some(artifact.runtime_files.len() as u32),
            bundle_sha256: (artifact.name == "imagick").then(|| artifact.sha256.clone()),
            root_file_count: (artifact.name == "imagick").then(|| imagick_root_count(artifact)),
            size: if uninstall { 0 } else { artifact.size_bytes },
            manual,
        };
        Ok(Prepared {
            binding,
            artifact,
            previous,
        })
    }
}

impl PhpExtensionStore for WindowsPhpExtensionStore {
    fn has_install_journal(&self, runtime: &RuntimeRecord) -> Result<bool, PortError> {
        PhpUpgradeStore::has_install_journal(self, runtime)
    }

    fn inspect(
        &self,
        runtime: &RuntimeRecord,
        sites: &[PhpSite],
        action: PhpExtensionAction,
        id: &str,
    ) -> Result<PhpExtensionBinding, PortError> {
        Ok(self
            .prepare_extension(runtime, sites, action, id, &list_php_extensions()?)?
            .binding)
    }

    fn apply(
        &self,
        runtime: &RuntimeRecord,
        sites: &[PhpSite],
        binding: &PhpExtensionBinding,
        plan_id: &str,
        commit: &mut dyn FnMut() -> Result<(), PortError>,
    ) -> Result<(), PortError> {
        if !valid_id(plan_id) {
            return Err(changed());
        }
        let catalog = list_php_extensions()?;
        let prepare = || {
            let checked = self.prepare_extension(
                runtime,
                sites,
                binding.action,
                &binding.artifact_id,
                &catalog,
            )?;
            if &checked.binding != binding {
                return Err(changed());
            }
            Ok(checked)
        };
        let prepared = prepare()?;
        let uninstall = binding.action == PhpExtensionAction::Uninstall;
        let bytes = if uninstall {
            None
        } else {
            Some(download(prepared.artifact)?)
        };
        let exe = executable(runtime)?;
        let _target = publication::lock_target(exe)?;
        let directory = exe.with_file_name("ext");
        let checked = prepare()?;
        let paths = files(&directory, &checked.artifact.dll_name);
        replace_extension(
            &paths,
            plan_id,
            checked.artifact,
            checked.previous.as_ref(),
            bytes.as_deref(),
            || {
                if uninstall {
                    check_unused(&self.data_root, runtime, sites, &binding.name)?;
                    if inspect_local(&paths, &catalog)?.is_some() {
                        return Err(changed());
                    }
                } else {
                    check_load(runtime, checked.artifact)?;
                }
                commit()
            },
        )
    }
}

#[cfg(test)]
mod tests;
