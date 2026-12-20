use super::{file_name, github::version_key, Asset, MAX_ASSET_BYTES};
use crate::catalog::checked_client_executable;
use crate::php_extensions::publication::{lock_dir, publish, read_lock};
use crate::php_files::{exists, open_entry, Access};
use crate::php_ini::{ini_hash, local_path};
use cxszn_menv_ports::PortError;
use std::{
    fs::{self, File},
    io::{Cursor, Read},
    path::{Path, PathBuf},
};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Storage::FileSystem::GetDriveTypeW,
        System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ},
    },
};

fn installation_matches(exe: &Path, registered: &Path) -> bool {
    let Ok(exe) = checked_client_executable(exe) else {
        return false;
    };
    exe.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("MEnv.exe"))
        && exe
            .parent()
            .is_some_and(|dir| dir.as_os_str().eq_ignore_ascii_case(registered))
        && checked_client_executable(&registered.join("uninstall.exe")).is_ok()
}

pub(super) fn installed_client() -> Result<bool, PortError> {
    let exe = std::env::current_exe()
        .map_err(|_| PortError::Platform("无法确定当前 MEnv 程序的位置。".into()))?;
    // The current-user NSIS hook records this directory only after installing Composer.
    let mut value = [0u16; 32768];
    let mut size = std::mem::size_of_val(&value) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\cxszn_menv"),
            w!("MEnvComposerDirectory"),
            RRF_RT_REG_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() || size < 2 || !size.is_multiple_of(2) {
        return Ok(false);
    }
    Ok(String::from_utf16(&value[..size as usize / 2 - 1])
        .is_ok_and(|dir| installation_matches(&exe, Path::new(&dir))))
}

fn invalid() -> PortError {
    PortError::Platform("更新包与发布清单不符或已被替换，已保留现有文件。".into())
}

fn inaccessible() -> PortError {
    PortError::Platform("无法安全访问更新目录，请检查路径、权限和文件占用。".into())
}

fn destination(root: &Path, version: &str, asset: &Asset) -> Result<PathBuf, PortError> {
    let root = local_path(root).map_err(|_| inaccessible())?;
    if !matches!(
        unsafe { GetDriveTypeW(&HSTRING::from(&root[..3])) },
        2 | 3 | 6
    ) || version_key(version).is_none()
        || !(1..=MAX_ASSET_BYTES).contains(&asset.size_bytes)
        || asset.file_name != file_name(version, asset.file_name.ends_with(".exe"))
    {
        return Err(invalid());
    }
    Ok(Path::new(&root)
        .join("updates")
        .join(version)
        .join(&asset.file_name))
}

// Hold ancestors without delete sharing until the final rename or launch has completed.
fn lock_parents(path: &Path, create: bool) -> Result<Option<Vec<File>>, PortError> {
    let parents: Vec<_> = path.ancestors().skip(1).collect();
    let mut locks = Vec::new();
    for dir in parents.into_iter().rev().skip(1) {
        if !exists(dir).map_err(|_| inaccessible())? {
            if !create {
                return Ok(None);
            }
            fs::create_dir(dir).map_err(|_| inaccessible())?;
        }
        locks.push(lock_dir(dir, false).map_err(|_| inaccessible())?);
    }
    Ok(Some(locks))
}

fn valid_setup(bytes: &[u8]) -> bool {
    if !bytes.starts_with(b"MZ") || bytes.len() < 64 {
        return false;
    }
    let offset = u32::from_le_bytes(bytes[60..64].try_into().unwrap()) as usize;
    let Some(pe) = bytes.get(offset..offset + 26) else {
        return false;
    };
    // The Windows x64 bundle uses an x86 NSIS bootstrapper.
    pe.starts_with(b"PE\0\0")
        && pe[22] & 2 != 0
        && pe[23] & 0x20 == 0
        && matches!(
            (&pe[4..6], &pe[24..26]),
            (b"\x4c\x01", b"\x0b\x01") | (b"\x64\x86", b"\x0b\x02")
        )
}

fn check_zip(version: &str, bytes: &[u8]) -> Result<(), PortError> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    if zip.offset() != 0 || zip.has_overlapping_files().map_err(|_| invalid())? {
        return Err(invalid());
    }
    let prefix = format!("cxszn_menv-{version}-windows-x64/");
    let mut total = 0u64;
    let mut main = false;
    for index in 0..zip.len() {
        let entry = zip.by_index_raw(index).map_err(|_| invalid())?;
        let name = entry.name().strip_prefix(&prefix).ok_or_else(invalid)?;
        total = total.saturating_add(entry.size());
        if !entry.is_file()
            || total > MAX_ASSET_BYTES
            || name.split('/').any(|part| {
                part.is_empty() || part.ends_with([' ', '.']) || part.contains(['\\', ':', '\0'])
            })
        {
            return Err(invalid());
        }
        main |= name == "MEnv.exe" && entry.size() > 0;
    }
    if !main {
        return Err(invalid());
    }
    Ok(())
}

fn verify(version: &str, asset: &Asset, bytes: &[u8]) -> Result<(), PortError> {
    if bytes.len() as u64 != asset.size_bytes || ini_hash(bytes) != asset.sha256 {
        return Err(invalid());
    }
    if asset.file_name.ends_with(".zip") {
        return check_zip(version, bytes);
    }
    if !valid_setup(bytes) {
        return Err(invalid());
    }
    Ok(())
}

fn verified_file(path: &Path, version: &str, asset: &Asset) -> Result<File, PortError> {
    let file = read_lock(path).map_err(|_| inaccessible())?;
    // Manual access rejects external hard links as well as reparse points.
    open_entry(path, Access::Manual).map_err(|_| invalid())?;
    if file.metadata().map_err(|_| inaccessible())?.len() != asset.size_bytes {
        return Err(invalid());
    }
    let mut bytes = Vec::with_capacity(asset.size_bytes as usize);
    (&file)
        .take(asset.size_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| inaccessible())?;
    verify(version, asset, &bytes)?;
    Ok(file)
}

pub(super) fn cached(
    root: &Path,
    version: &str,
    asset: &Asset,
) -> Result<Option<PathBuf>, PortError> {
    let path = destination(root, version, asset)?;
    let Some(_parents) = lock_parents(&path, false)? else {
        return Ok(None);
    };
    if !exists(&path).map_err(|_| inaccessible())? {
        return Ok(None);
    }
    verified_file(&path, version, asset)?;
    Ok(Some(path))
}

pub(super) fn save(
    root: &Path,
    version: &str,
    asset: &Asset,
    bytes: &[u8],
) -> Result<PathBuf, PortError> {
    let path = destination(root, version, asset)?;
    verify(version, asset, bytes)?;
    let _parents = lock_parents(&path, true)?.ok_or_else(inaccessible)?;
    if exists(&path).map_err(|_| inaccessible())? {
        verified_file(&path, version, asset)?;
    } else {
        let id =
            unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|_| inaccessible())?;
        publish(&path, &format!("{id:?}"), bytes).map_err(|_| inaccessible())?;
    }
    Ok(path)
}

fn prepare_open(
    root: &Path,
    version: &str,
    asset: &Asset,
    installer: bool,
) -> Result<(PathBuf, Vec<File>), PortError> {
    let path = destination(root, version, asset)?;
    if installer && asset.file_name != file_name(version, true) {
        return Err(invalid());
    }
    let mut locks = lock_parents(&path, false)?.ok_or_else(inaccessible)?;
    locks.push(verified_file(&path, version, asset)?);
    Ok((path, locks))
}

fn installer_command(path: &Path) -> std::process::Command {
    let mut command = std::process::Command::new(path);
    // NSIS otherwise defaults to uninstalling the previous client before the wizard finishes.
    command.arg("/UPDATE").current_dir(path.parent().unwrap());
    command
}

pub(super) fn open(
    root: &Path,
    version: &str,
    asset: &Asset,
    installer: bool,
) -> Result<(), PortError> {
    let (path, _locks) = prepare_open(root, version, asset, installer)?;
    let directory = path.parent().unwrap();
    if !installer {
        return crate::web_actions::open_site_directory(directory)
            .map_err(|_| PortError::Platform("无法打开更新目录，请检查目录权限。".into()));
    }
    installer_command(&path).spawn().map(|_| ()).map_err(|_| {
        PortError::Platform("无法启动 MEnv 更新向导，请检查文件占用和执行权限。".into())
    })
}

#[cfg(test)]
mod tests;
