use super::*;
use crate::php_extension_catalog::PhpExtensionArtifact;
use crate::php_extensions::{
    imagick_root_count, install_for_upgrade, lock_installed_extension, managed_extensions,
};
use cxszn_menv_domain::PhpExtensionMigration;
use std::collections::BTreeSet;

pub(super) fn plan(
    runtime: &RuntimeRecord,
    config: &Config,
    fresh: Option<(&str, &PhpArtifactInstallSpec)>,
) -> Result<Vec<PhpExtensionMigration>, PortError> {
    let ext = Path::new(&runtime.executable_path).with_file_name("ext");
    let managed = managed_extensions(runtime)?;
    let mut names: BTreeSet<_> = config.external.iter().cloned().collect();
    names.extend(managed.iter().map(|item| item.name.clone()));
    if exists(&ext.join(IMAGICK_DIR))? {
        names.insert("imagick".into());
    }
    for file in extension_files(&ext)? {
        let dll = file.to_ascii_lowercase();
        let name = dll
            .strip_prefix("php_")
            .and_then(|stem| stem.strip_suffix(".dll"))
            .ok_or_else(invalid)?;
        if !bundled(name) {
            names.insert(name.to_owned());
        }
    }
    Ok(names
        .into_iter()
        .map(|name| {
            let artifact = managed.iter().find(|entry| entry.name == name);
            classify(&name, config, artifact, fresh)
        })
        .collect())
}

fn supports(artifact: &PhpExtensionArtifact, version: &str, spec: &PhpArtifactInstallSpec) -> bool {
    let Some((php, build)) = spec.file_name.split_once("-Win32-") else {
        return false;
    };
    let Some(compiler) = build.strip_suffix("-x64.zip") else {
        return false;
    };
    let flavor = if php == format!("php-{version}-nts") {
        "nts"
    } else if php == format!("php-{version}") {
        "ts"
    } else {
        return false;
    };
    artifact.matches(version, flavor, "x86_64", compiler)
}

pub(super) fn classify(
    name: &str,
    config: &Config,
    artifact: Option<&PhpExtensionArtifact>,
    fresh: Option<(&str, &PhpArtifactInstallSpec)>,
) -> PhpExtensionMigration {
    use PhpExtensionMigrationAction::*;
    let enabled = config.modules.iter().any(|(module, _)| module == name);
    let issue = match artifact {
        _ if config.blocked.iter().any(|module| module == name) => {
            Some("指向外部路径或无法确认的 DLL")
        }
        None => Some("缺少可验证的 MEnv 安装记录或兼容的签名构建"),
        Some(a)
            if config
                .modules
                .iter()
                .any(|(module, zend)| module == name && *zend != a.zend_extension) =>
        {
            Some("php.ini 加载指令与签名构建不符")
        }
        Some(a) if fresh.is_some_and(|(version, spec)| !supports(a, version, spec)) => {
            Some("与目标 PHP 的版本、架构、线程类型或编译器不兼容")
        }
        _ => None,
    };
    let (action, reason) = match (fresh, issue, artifact) {
        (_, Some(issue), _) if enabled => (Block, format!("{name} {issue}。请先在对应版本的 php.ini 停用此扩展，或安装并配置兼容的受管版本后重试。")),
        (None, _, _) => (ReuseTarget, "沿用目标版本的扩展和启用状态，不覆盖任何文件。".into()),
        (Some(_), Some(issue), _) => (KeepSource, format!("{name} {issue}，仅保留在原版本。")),
        (Some(_), None, Some(a)) if a.name == "imagick" => {
            let root = imagick_root_count(a);
            let private = 1 + a.runtime_files.len() - root as usize;
            (Migrate, format!(r"从签名清单重新下载同一构建。{root} 个 DLL 放在 PHP 根目录，{private} 个文件（含主 DLL）放在 ext\{IMAGICK_DIR}。出现同名冲突时停止，不覆盖已有文件。验证加载后保留原启用状态。"))
        }
        (Some(_), None, _) => (Migrate, "从签名清单重新下载同一构建，验证加载后保留原启用状态。".into()),
    };
    PhpExtensionMigration {
        dll_name: format!("php_{name}.dll"),
        artifact_id: artifact.map(|a| a.artifact_id.clone()),
        enabled,
        action,
        reason,
    }
}

pub(super) fn stage(
    root: &Path,
    binding: &PhpUpgradeBinding,
    flavor: &PhpThreadSafety,
) -> Result<(), PortError> {
    let ids = binding
        .extension_migrations
        .iter()
        .filter(|item| item.action == PhpExtensionMigrationAction::Migrate)
        .map(|item| item.artifact_id.clone().ok_or_else(invalid))
        .collect::<Result<Vec<_>, _>>()?;
    if ids.is_empty() {
        return Ok(());
    }
    let runtime = target_record(root, &binding.target_version, flavor)?;
    install_for_upgrade(&runtime, &ids)
}

// Keep the approved files stable through the final probe or commit.
pub(super) fn lock_migrations(
    runtime: &RuntimeRecord,
    binding: &PhpUpgradeBinding,
) -> Result<Vec<std::fs::File>, PortError> {
    let expected = binding.extension_migrations.iter().filter(|item| {
        item.action == PhpExtensionMigrationAction::Migrate
            || (item.action == PhpExtensionMigrationAction::ReuseTarget
                && item.artifact_id.is_some())
    });
    let ext = Path::new(&runtime.executable_path).with_file_name("ext");
    let changed = |dll: &str| failed(format!("{dll} 或安装记录已改变，请重新检查扩展。"));
    let mut locks = Vec::new();
    for item in expected.clone() {
        let id = item.artifact_id.as_deref().ok_or_else(invalid)?;
        locks.extend(lock_installed_extension(&ext, id).map_err(|_| changed(&item.dll_name))?);
    }
    if !locks.is_empty() {
        let installed = managed_extensions(runtime)?;
        for item in expected {
            if !installed.iter().any(|a| {
                a.dll_name == item.dll_name && Some(&a.artifact_id) == item.artifact_id.as_ref()
            }) {
                return Err(changed(&item.dll_name));
            }
        }
    }
    Ok(locks)
}
