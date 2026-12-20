//! Compare declared project extension requirements with modules loaded by the selected PHP.
use crate::site_project::{
    php_compatibility, project_root_path, read_composer, read_composer_lock,
};
use cxszn_menv_ports::PortError;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

const LARAVEL_EXTENSIONS: &[&str] = &[
    "ctype",
    "curl",
    "dom",
    "fileinfo",
    "filter",
    "hash",
    "mbstring",
    "openssl",
    "pcre",
    "pdo",
    "session",
    "tokenizer",
    "xml",
];

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequirementReport {
    pub requirements: Vec<ExtensionRequirement>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionRequirement {
    pub extension: String,
    pub constraint: String,
    pub source: String,
    pub dev_only: bool,
    pub installed_version: Option<String>,
    pub status: RequirementStatus,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RequirementStatus {
    Satisfied,
    Missing,
    VersionMismatch,
    NeedsReview,
}

pub fn check(
    root: &Path,
    laravel: bool,
    modules: &BTreeMap<String, String>,
) -> Result<RequirementReport, PortError> {
    let root = project_root_path(root)?;
    let modules = modules
        .iter()
        .map(|(name, version)| {
            (
                name.to_ascii_lowercase().replace(' ', "-"),
                version.as_str(),
            )
        })
        .collect();
    let mut report = RequirementReport::default();
    if laravel {
        report
            .requirements
            .extend(LARAVEL_EXTENSIONS.iter().map(|&extension| {
                requirement(
                    extension,
                    "*",
                    "Laravel 12/13 官方基础要求",
                    false,
                    &modules,
                )
            }));
    }

    let composer_present = match read_composer(&root) {
        Ok(Some(manifest)) => {
            for (section, dev_only) in [("require", false), ("require-dev", true)] {
                let source = format!("composer.json {section}");
                if !report.collect_links(manifest.get(section), &source, dev_only, &modules) {
                    report.warnings.push(format!(
                        "{source} 包含格式异常的扩展要求，部分要求需要人工核对。"
                    ));
                }
            }
            true
        }
        Ok(None) => {
            report
                .warnings
                .push("项目根目录没有 composer.json，无法读取 Composer 直接依赖。".into());
            false
        }
        Err(_) => {
            report.warnings.push(
                "无法读取 composer.json，请核对 JSON 格式及 128 KiB 上限，文件须为本地普通文件。"
                    .into(),
            );
            true
        }
    };

    match read_composer_lock(&root) {
        Ok(Some(lock)) => {
            for (section, dev_only) in [("packages", false), ("packages-dev", true)] {
                if !report.collect_locked_packages(&lock, section, dev_only, &modules) {
                    report.warnings.push(format!(
                        "composer.lock 的 {section} 格式异常，部分间接依赖需要人工核对。"
                    ));
                }
            }
        }
        Ok(None) if composer_present => {
            report
                .warnings
                .push("未找到 composer.lock，无法核对间接依赖的扩展要求。".into());
        }
        Ok(None) => {}
        Err(_) => {
            report.warnings.push(
                "无法读取 composer.lock，请核对 JSON 格式及 8 MiB 上限，文件须为本地普通文件。"
                    .into(),
            );
        }
    }
    Ok(report)
}

impl RequirementReport {
    fn collect_links(
        &mut self,
        links: Option<&Value>,
        source: &str,
        dev_only: bool,
        modules: &BTreeMap<String, &str>,
    ) -> bool {
        let Some(links) = links else { return true };
        let Some(links) = links.as_object() else {
            return false;
        };
        let mut valid = true;
        for (name, constraint) in links {
            let name = name.to_ascii_lowercase();
            let Some(extension) = name.strip_prefix("ext-") else {
                continue;
            };
            if !identifier(extension) {
                valid = false;
                continue;
            }
            let constraint = constraint.as_str().filter(|value| {
                !value.trim().is_empty()
                    && value.len() <= 128
                    && value.bytes().all(|byte| {
                        byte.is_ascii_alphanumeric() || b" .*,<>~=^|!@-+_#/".contains(&byte)
                    })
            });
            valid &= constraint.is_some();
            self.requirements.push(requirement(
                extension,
                constraint.unwrap_or("（约束格式异常）"),
                source,
                dev_only,
                modules,
            ));
        }
        valid
    }

    fn collect_locked_packages(
        &mut self,
        lock: &Value,
        section: &str,
        dev_only: bool,
        modules: &BTreeMap<String, &str>,
    ) -> bool {
        let Some(packages) = lock.get(section) else {
            return dev_only;
        };
        let Some(packages) = packages.as_array() else {
            return false;
        };
        let mut valid = true;
        for package in packages {
            let name = package.get("name").and_then(Value::as_str).filter(|value| {
                value.len() <= 128
                    && value
                        .split_once('/')
                        .is_some_and(|(vendor, name)| identifier(vendor) && identifier(name))
            });
            valid &= name.is_some();
            let source = format!("composer.lock {}", name.unwrap_or(section));
            valid &= self.collect_links(package.get("require"), &source, dev_only, modules);
        }
        valid
    }
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
}

fn requirement(
    extension: &str,
    constraint: &str,
    source: &str,
    dev_only: bool,
    modules: &BTreeMap<String, &str>,
) -> ExtensionRequirement {
    // Composer calls the module ext-zend-opcache. The native probe normalizes it to opcache.
    let installed = modules
        .get(extension)
        .or_else(|| match extension {
            "zend-opcache" => modules.get("opcache"),
            "opcache" => modules.get("zend-opcache"),
            _ => None,
        })
        .copied();
    let status = match installed {
        None => RequirementStatus::Missing,
        Some(_) if matches!(constraint.trim(), "*" | "x" | "X") => RequirementStatus::Satisfied,
        Some(version) => {
            let comparable = match version.split('.').count() {
                1 => format!("{version}.0.0"),
                2 => format!("{version}.0"),
                _ => version.to_owned(),
            };
            match php_compatibility(constraint.trim(), &comparable) {
                Some(true) => RequirementStatus::Satisfied,
                Some(false) => RequirementStatus::VersionMismatch,
                None => RequirementStatus::NeedsReview,
            }
        }
    };
    ExtensionRequirement {
        extension: extension.into(),
        constraint: constraint.into(),
        source: source.into(),
        dev_only,
        installed_version: installed
            .filter(|version| !version.is_empty())
            .map(str::to_owned),
        status,
    }
}

#[cfg(test)]
#[path = "site_requirements_tests.rs"]
mod tests;
