//! Read-only project metadata for local PHP websites.
use crate::php_server::normalized_docroot;
use cxszn_menv_ports::PortError;
use serde::Serialize;
use serde_json::Value;
use std::fs;
use std::io::{self, Read};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    GetFinalPathNameByHandleW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_NAME_NORMALIZED, FILE_SHARE_READ,
};

const COMPOSER_LIMIT: u64 = 128 * 1024;
const LARAVEL_ROUTER: &str =
    "vendor/laravel/framework/src/Illuminate/Foundation/resources/server.php";
const PROJECT_INI_DIRECTORY: &str = ".cxszn_menv";
const PROJECT_INI_EXPOSURE: &str =
    "运行目录可能暴露 .cxszn_menv 中的配置，请选择 public 等公开运行目录，或将配置移至公开目录之外。";

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectReport {
    pub project_root: String,
    pub framework: String,
    pub run_directory: String,
    pub directories: Vec<String>,
    pub docroot: String,
    pub entry: Option<String>,
    pub php_requirement: Option<String>,
    pub php_compatible: Option<bool>,
    pub composer_ready: Option<bool>,
    pub laravel_router: Option<String>,
    pub warnings: Vec<String>,
    pub blockers: Vec<String>,
}

pub fn resolve_docroot(project_root: &Path, run_directory: &str) -> Result<PathBuf, PortError> {
    let project_root = project_root_path(project_root)?;
    let docroot = resolve_in_project(&project_root, run_directory)?;
    let composer = read_composer(&project_root).ok().flatten();
    validate_serve_directory(
        &project_root,
        &docroot,
        detect_framework(&project_root, composer.as_ref()),
    )?;
    Ok(docroot)
}

pub(crate) fn project_root_path(path: &Path) -> Result<PathBuf, PortError> {
    let root = normalized_docroot(path)?;
    reject_project_ini_directory(&root)?;
    let inside_private_tree = root.iter().any(|part| {
        matches!(
            part.to_string_lossy().to_ascii_lowercase().as_str(),
            ".git" | ".svn" | ".hg" | "vendor" | "node_modules"
        )
    });
    if inside_private_tree
        || !root
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(allowed_directory_name)
    {
        return Err(PortError::InvalidPath(
            "不能将受保护的目录用作网站项目根目录。".into(),
        ));
    }
    Ok(root)
}

fn resolve_in_project(project_root: &Path, run_directory: &str) -> Result<PathBuf, PortError> {
    if run_directory == "." {
        return Ok(project_root.to_path_buf());
    }
    reject_project_ini_directory(Path::new(run_directory))?;
    let invalid = || PortError::InvalidPath("运行目录必须是项目内的普通相对目录。".into());
    let mut target = project_root.to_path_buf();
    for part in run_directory.split(['/', '\\']) {
        if !allowed_directory_name(part) {
            return Err(invalid());
        }
        target.push(part);
    }
    let target = normalized_docroot(&target)?;
    let relative = target.strip_prefix(project_root).map_err(|_| invalid())?;
    // The canonical spelling also catches alternate 8.3 names for protected directories.
    reject_project_ini_directory(relative)?;
    if !relative
        .iter()
        .all(|part| part.to_str().is_some_and(allowed_directory_name))
    {
        return Err(invalid());
    }
    Ok(target)
}

fn reject_project_ini_directory(path: &Path) -> Result<(), PortError> {
    if path
        .iter()
        .any(|part| part.eq_ignore_ascii_case(PROJECT_INI_DIRECTORY))
    {
        return Err(PortError::InvalidPath(PROJECT_INI_EXPOSURE.into()));
    }
    Ok(())
}

fn allowed_directory_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with([' ', '.'])
        && !name.contains([':', '"', '<', '>', '|', '*', '?'])
        && !name.chars().any(char::is_control)
        && !matches!(
            name.to_ascii_lowercase().as_str(),
            "app"
                | "application"
                | "backup"
                | "backups"
                | "bootstrap"
                | "cache"
                | "config"
                | "configs"
                | "configuration"
                | "database"
                | "logs"
                | "node_modules"
                | "private"
                | "runtime"
                | "secrets"
                | "src"
                | "storage"
                | "tests"
                | "vendor"
        )
}

pub fn inspect(
    project_root: &Path,
    run_directory: Option<&str>,
    php_version: Option<&str>,
) -> Result<ProjectReport, PortError> {
    let project_root = project_root_path(project_root)?;
    let mut warnings = Vec::new();
    let mut blockers = Vec::new();
    let composer = match read_composer(&project_root) {
        Ok(manifest) => manifest,
        Err(_) => {
            warnings
                .push("无法读取 composer.json，文件必须是有效且未超过 128 KiB 的本地文件。".into());
            None
        }
    };
    let framework = detect_framework(&project_root, composer.as_ref());
    let dedicated_roots: &[&str] = match framework {
        "laravel" | "thinkphp" | "codeigniter" => &["public"],
        "symfony" => &["public", "web"],
        "yii2" => &["web", "frontend/web", "backend/web"],
        "wordpress" => &[],
        _ if composer.is_some() || safe_file(&project_root, "public/index.php").is_some() => {
            &["public"]
        }
        _ => &[],
    };
    let docroot = match run_directory {
        Some(directory) => resolve_in_project(&project_root, directory)?,
        None => match dedicated_roots
            .iter()
            .find_map(|directory| resolve_in_project(&project_root, directory).ok())
        {
            Some(directory) => directory,
            None if has_dedicated_root(framework) => {
                return Err(PortError::InvalidPath(format!(
                    "未找到可用的框架公开目录，请选择或创建 {}。",
                    dedicated_roots.join("、")
                )));
            }
            None => project_root.clone(),
        },
    };
    validate_serve_directory(&project_root, &docroot, framework)?;
    let run_directory = if docroot == project_root {
        ".".to_owned()
    } else {
        docroot
            .strip_prefix(&project_root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/")
    };
    let directories = list_directories(&project_root, &run_directory);
    let entry = ["index.php", "index.html"]
        .into_iter()
        .find(|file| safe_file(&docroot, file).is_some())
        .map(str::to_owned);

    let has_php_framework = !matches!(framework, "php" | "custom");
    if entry.is_none() {
        let issue = "运行目录未找到 index.php 或 index.html。".into();
        if has_php_framework {
            blockers.push(issue);
        } else {
            warnings.push(issue);
        }
    }

    let php_requirement = composer
        .as_ref()
        .and_then(|manifest| manifest.pointer("/require/php"))
        .and_then(Value::as_str)
        .map(str::trim);
    let php_compatible = php_requirement
        .zip(php_version)
        .and_then(|(requirement, version)| php_compatibility(requirement, version));
    match php_compatible {
        Some(false) => blockers.push("所选 PHP 版本不满足 composer.json 声明的要求。".into()),
        None if php_requirement.is_some() && php_version.is_some() => {
            warnings.push("无法判断所选 PHP 版本是否满足 composer.json 声明的要求。".into());
        }
        _ => {}
    }
    let php_requirement = php_requirement
        .filter(|value| {
            value.len() <= 128
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || b" ^~<>=!.,*xXvV|-+\t".contains(&byte))
        })
        .map(str::to_owned);
    let composer_ready = (composer.is_some() || has_dedicated_root(framework))
        .then(|| safe_file(&project_root, "vendor/autoload.php").is_some());
    if composer_ready == Some(false) {
        blockers.push("未找到 Composer 依赖入口 vendor/autoload.php。".into());
    }
    let laravel_router = if framework == "laravel" {
        let router = safe_file(&project_root, LARAVEL_ROUTER);
        if router.is_none() {
            warnings.push(
                "未找到可用的 Laravel 路由脚本 server.php，请检查项目的 Composer 依赖。".into(),
            );
        }
        router.map(|path| path.to_string_lossy().into_owned())
    } else {
        None
    };

    Ok(ProjectReport {
        project_root: project_root.to_string_lossy().into_owned(),
        framework: framework.into(),
        run_directory,
        directories,
        docroot: docroot.to_string_lossy().into_owned(),
        entry,
        php_requirement,
        php_compatible,
        composer_ready,
        laravel_router,
        warnings,
        blockers,
    })
}

fn has_dedicated_root(framework: &str) -> bool {
    matches!(
        framework,
        "laravel" | "thinkphp" | "symfony" | "yii2" | "codeigniter"
    )
}

fn validate_serve_directory(
    project_root: &Path,
    docroot: &Path,
    framework: &str,
) -> Result<(), PortError> {
    let config = docroot.join(PROJECT_INI_DIRECTORY);
    let exposes_project_ini = match fs::symlink_metadata(&config) {
        Ok(metadata) if !clean_entry(&metadata) => true,
        Ok(metadata) => {
            metadata.is_dir()
                && !matches!(fs::symlink_metadata(config.join("php.ini")), Err(error) if error.kind() == io::ErrorKind::NotFound)
        }
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    };
    if exposes_project_ini {
        return Err(PortError::InvalidPath(PROJECT_INI_EXPOSURE.into()));
    }
    for sensitive in [
        ".env",
        ".env.local",
        ".env.production",
        ".env.development",
        ".env.testing",
        ".git",
        "composer.json",
        "composer.lock",
        "php.ini",
    ] {
        if !matches!(fs::symlink_metadata(docroot.join(sensitive)), Err(error) if error.kind() == io::ErrorKind::NotFound)
        {
            return Err(PortError::InvalidPath(format!(
                "运行目录可能暴露 {sensitive}，请选择公开运行目录。"
            )));
        }
    }
    if docroot == project_root && has_dedicated_root(framework) {
        return Err(PortError::InvalidPath(
            "框架项目根目录可能暴露源码和配置，请选择公开运行目录。".into(),
        ));
    }
    Ok(())
}

fn detect_framework(root: &Path, composer: Option<&Value>) -> &'static str {
    let requires = |package: &str| {
        composer.is_some_and(|manifest| {
            manifest
                .get("require")
                .is_some_and(|require| require.get(package).is_some())
                || manifest.get("name").and_then(Value::as_str) == Some(package)
        })
    };
    let file = |name| safe_file(root, name).is_some();
    if requires("laravel/framework") || (file("artisan") && file("bootstrap/app.php")) {
        "laravel"
    } else if requires("topthink/framework") || (file("think") && file("public/index.php")) {
        "thinkphp"
    } else if requires("symfony/framework-bundle")
        || requires("symfony/symfony")
        || (file("bin/console") && file("config/bundles.php"))
    {
        "symfony"
    } else if requires("yiisoft/yii2")
        || (file("yii") && (file("web/index.php") || file("frontend/web/index.php")))
    {
        "yii2"
    } else if requires("codeigniter4/framework")
        || requires("codeigniter/framework")
        || (file("spark") && file("app/Config/Paths.php"))
        || file("system/core/CodeIgniter.php")
    {
        "codeigniter"
    } else if file("wp-settings.php") && file("wp-includes/version.php") {
        "wordpress"
    } else if file("index.php") || file("public/index.php") {
        "php"
    } else {
        "custom"
    }
}

fn list_directories(root: &Path, selected: &str) -> Vec<String> {
    const MAX_DIRECTORIES: usize = 64;
    const MAX_ENTRIES: usize = 512;
    let mut directories = vec![".".to_owned()];
    let mut remaining_entries = MAX_ENTRIES;
    let mut index = 0;
    while index < directories.len()
        && directories.len() < MAX_DIRECTORIES - 1
        && remaining_entries > 0
    {
        let parent = directories[index].clone();
        index += 1;
        if parent.contains('/') {
            continue;
        }
        let Ok(entries) = fs::read_dir(root.join(&parent)) else {
            continue;
        };
        for entry in entries.take(remaining_entries) {
            remaining_entries -= 1;
            let Ok(entry) = entry else { continue };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if allowed_directory_name(&name)
                && entry
                    .metadata()
                    .is_ok_and(|metadata| clean_entry(&metadata) && metadata.is_dir())
            {
                let name = if parent == "." {
                    name
                } else {
                    format!("{parent}/{name}")
                };
                directories.push(name);
                if directories.len() == MAX_DIRECTORIES - 1 {
                    break;
                }
            }
        }
    }
    if !directories.iter().any(|directory| directory == selected) {
        directories.push(selected.into());
    }
    directories[1..].sort_unstable();
    directories
}

fn clean_entry(metadata: &fs::Metadata) -> bool {
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
}

fn safe_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        let metadata = fs::symlink_metadata(&path).ok()?;
        if !clean_entry(&metadata)
            || (parts.peek().is_some() && !metadata.is_dir())
            || (parts.peek().is_none() && !metadata.is_file())
        {
            return None;
        }
    }
    Some(path)
}

pub(crate) fn read_composer(root: &Path) -> io::Result<Option<Value>> {
    read_composer_metadata(root, "composer.json", COMPOSER_LIMIT)
}

pub(crate) fn read_composer_lock(root: &Path) -> io::Result<Option<Value>> {
    read_composer_metadata(root, "composer.lock", 8 * 1024 * 1024)
}

fn read_composer_metadata(root: &Path, name: &str, limit: u64) -> io::Result<Option<Value>> {
    let path = root.join(name);
    let file = match fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid Composer metadata");
    let metadata = file.metadata()?;
    if !clean_entry(&metadata) || !metadata.is_file() || metadata.len() > limit {
        return Err(invalid());
    }
    // Verify the opened file before reading if any ancestor changed after root validation.
    let mut final_path = vec![0; path.as_os_str().len() + 5];
    let length = unsafe {
        GetFinalPathNameByHandleW(
            HANDLE(file.as_raw_handle()),
            &mut final_path,
            FILE_NAME_NORMALIZED,
        )
    } as usize;
    if length == 0 || length >= final_path.len() {
        return Err(invalid());
    }
    let actual = String::from_utf16(&final_path[..length]).map_err(|_| invalid())?;
    if !actual
        .strip_prefix(r"\\?\")
        .zip(path.to_str())
        .is_some_and(|(actual, expected)| actual.eq_ignore_ascii_case(expected))
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(invalid());
    }
    let manifest: Value = serde_json::from_slice(&bytes)?;
    manifest
        .is_object()
        .then_some(Some(manifest))
        .ok_or_else(invalid)
}

type Version = [u32; 3];

fn numeric_version(value: &str) -> Option<(Version, usize)> {
    let mut version = [0; 3];
    let mut count = 0;
    for part in value.strip_prefix(['v', 'V']).unwrap_or(value).split('.') {
        if part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        *version.get_mut(count)? = part.parse().ok()?;
        count += 1;
    }
    Some((version, count))
}

fn next_version(mut version: Version, index: usize) -> Option<Version> {
    version[index] = version[index].checked_add(1)?;
    version[index + 1..].fill(0);
    Some(version)
}

fn satisfies(version: Version, operator: &str, bound: &str) -> Option<bool> {
    if matches!(operator, "" | "=") && matches!(bound, "*" | "x" | "X") {
        return Some(true);
    }
    if matches!(operator, "" | "=") {
        if let Some((prefix, wildcard)) = bound.rsplit_once('.') {
            if matches!(wildcard, "*" | "x" | "X") {
                let (lower, count) = numeric_version(prefix)?;
                return (count <= 2).then(|| version[..count] == lower[..count]);
            }
        }
    }
    let (lower, count) = numeric_version(bound)?;
    Some(match operator {
        "" | "=" | "==" => version == lower,
        "!=" | "<>" => version != lower,
        "<" => version < lower,
        "<=" => version <= lower,
        ">" => version > lower,
        ">=" => version >= lower,
        "~" => version >= lower && version < next_version(lower, usize::from(count == 3))?,
        "^" => {
            let index = lower
                .iter()
                .take(count - 1)
                .take_while(|&&part| part == 0)
                .count();
            version >= lower && version < next_version(lower, index)?
        }
        _ => return None,
    })
}

pub(crate) fn php_compatibility(requirement: &str, version: &str) -> Option<bool> {
    let (version, 3) = numeric_version(version)? else {
        return None;
    };
    if requirement.len() > 128 {
        return None;
    }
    // shortcut: stable numeric Composer constraints only, use a Composer-compatible parser if pre-releases are supported.
    let requirement = requirement.replace("||", "|");
    let mut matches_alternative = false;
    for alternative in requirement.split('|') {
        let mut matches_all = true;
        for clause in alternative.split(',') {
            let mut tokens = clause.split_ascii_whitespace().peekable();
            tokens.peek()?;
            while let Some(token) = tokens.next() {
                if tokens.next_if_eq(&"-").is_some() {
                    let (lower, _) = numeric_version(token)?;
                    let (upper, count) = numeric_version(tokens.next()?)?;
                    matches_all &= version >= lower
                        && if count == 3 {
                            version <= upper
                        } else {
                            version < next_version(upper, count - 1)?
                        };
                    continue;
                }
                let operator_end = token
                    .find(|character: char| !"~^<>=!".contains(character))
                    .unwrap_or(token.len());
                let (operator, bound) = token.split_at(operator_end);
                let bound = if bound.is_empty() {
                    tokens.next()?
                } else {
                    bound
                };
                matches_all &= satisfies(version, operator, bound)?;
            }
        }
        matches_alternative |= matches_all;
    }
    Some(matches_alternative)
}

#[cfg(test)]
#[path = "site_project_tests.rs"]
mod tests;
