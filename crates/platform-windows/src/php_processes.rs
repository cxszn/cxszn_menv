use crate::php_ini::{ensure_no_reparse, local_path};
use cxszn_menv_domain::PhpProcess;
use cxszn_menv_ports::PortError;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{Owned, PWSTR};
use windows::Win32::Foundation::{
    ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME, HANDLE, STILL_ACTIVE, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows::Win32::Security::{
    EqualSid, GetTokenInformation, TokenUser, SECURITY_MAX_SID_SIZE, TOKEN_QUERY, TOKEN_USER,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenProcessToken,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
};

fn inspect_error(error: windows::core::Error) -> PortError {
    PortError::Platform(format!("无法核对 PHP 进程，请检查访问权限并重试。{error}"))
}

// TOKEN_USER contains a pointer into the same buffer, which must stay in place.
#[repr(C)]
struct User {
    token: TOKEN_USER,
    sid: [u8; SECURITY_MAX_SID_SIZE as usize],
}

fn user(process: HANDLE) -> windows::core::Result<Box<User>> {
    let mut token = Owned::<HANDLE>::default();
    let mut info = Box::new(User {
        token: TOKEN_USER::default(),
        sid: [0; SECURITY_MAX_SID_SIZE as usize],
    });
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut *token)?;
        GetTokenInformation(
            *token,
            TokenUser,
            Some(std::ptr::from_mut(&mut *info).cast()),
            size_of::<User>() as u32,
            &mut 0,
        )?;
    }
    Ok(info)
}

fn exited(process: HANDLE) -> Result<bool, PortError> {
    let mut code = 0;
    unsafe { GetExitCodeProcess(process, &mut code) }.map_err(inspect_error)?;
    Ok(code != STILL_ACTIVE.0 as u32)
}

fn identify(
    process: HANDLE,
    pid: u32,
    directory: &Path,
    executable: String,
) -> Result<Option<PhpProcess>, PortError> {
    let mut buffer = vec![0u16; 32768];
    let mut len = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        )
    }
    .map_err(inspect_error)?;
    let image = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
    let expected = directory.join(&executable);
    if !image.as_os_str().eq_ignore_ascii_case(expected.as_os_str()) {
        return Ok(None);
    }
    ensure_no_reparse(&image, false)?;
    if image != expected {
        // Case-sensitive Windows directories can have two different entries with the same folded name.
        let canonical = |p: &Path| {
            p.canonicalize()
                .map_err(|e| PortError::Platform(format!("无法核对 PHP 进程路径。{e}")))
        };
        if canonical(&image)? != canonical(&expected)? {
            return Ok(None);
        }
    }
    let owner = user(process).map_err(inspect_error)?;
    let current = user(unsafe { GetCurrentProcess() }).map_err(inspect_error)?;
    if unsafe { EqualSid(owner.token.User.Sid, current.token.User.Sid) }.is_err() {
        return Err(PortError::Platform(
            "其他用户正在运行此版本的 PHP，请先由该用户关闭进程。".into(),
        ));
    }
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            process,
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )
    }
    .map_err(inspect_error)?;
    let ticks = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    Ok(Some(PhpProcess {
        pid,
        executable,
        created_at: ticks.to_string(),
    }))
}

fn collect(
    directory: &Path,
    approved: Option<&[PhpProcess]>,
) -> Result<Vec<(PhpProcess, Owned<HANDLE>)>, PortError> {
    let directory = PathBuf::from(local_path(directory)?);
    ensure_no_reparse(&directory, false)?;
    let snapshot = unsafe {
        Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(inspect_error)?)
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = Vec::new();
    let mut next = unsafe { Process32FirstW(*snapshot, &mut entry) };
    while next.is_ok() {
        let pid = entry.th32ProcessID;
        let name = entry.szExeFile.split(|&v| v == 0).next().unwrap();
        let executable = String::from_utf16_lossy(name).to_ascii_lowercase();
        next = unsafe { Process32NextW(*snapshot, &mut entry) };
        if !matches!(
            executable.as_str(),
            "php.exe" | "php-cgi.exe" | "php-win.exe" | "phpdbg.exe"
        ) {
            continue;
        }
        let query = match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
            Ok(handle) => unsafe { Owned::new(handle) },
            Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => continue,
            Err(e) => {
                return Err(PortError::Platform(format!(
                    "无法读取 PHP 进程 {pid} 的路径，无法判断是否属于此版本。请检查权限后重试。{e}"
                )))
            }
        };
        let identity = identify(*query, pid, &directory, executable);
        if matches!(identity, Ok(None)) || exited(*query)? {
            continue;
        }
        let Some(info) = identity? else { continue };
        let process = if let Some(items) = approved {
            if !items.contains(&info) {
                return Err(PortError::PhpProcessesChanged);
            }
            let rights =
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | PROCESS_TERMINATE;
            let target = match unsafe { OpenProcess(rights, false, pid) } {
                Ok(handle) => unsafe { Owned::new(handle) },
                Err(_) if exited(*query)? => continue,
                Err(e) => {
                    return Err(PortError::Platform(format!(
                        "无法取得 PHP 进程 {pid} 的停止权限，请手动关闭后重试。{e}"
                    )))
                }
            };
            let rechecked = identify(*target, pid, &directory, info.executable.clone());
            if unsafe { WaitForSingleObject(*target, 0) } == WAIT_OBJECT_0 {
                continue;
            }
            if rechecked?.as_ref() != Some(&info) {
                return Err(PortError::PhpProcessesChanged);
            }
            target
        } else {
            query
        };
        found.push((info, process));
    }
    if let Err(e) = next {
        if e.code() != ERROR_NO_MORE_FILES.to_hresult() {
            return Err(inspect_error(e));
        }
    }
    found.sort_unstable_by_key(|(info, _)| info.pid);
    Ok(found)
}

pub(crate) fn list(directory: &Path) -> Result<Vec<PhpProcess>, PortError> {
    Ok(collect(directory, None)?
        .into_iter()
        .map(|(info, _)| info)
        .collect())
}

pub(crate) fn stop(directory: &Path, approved: &[PhpProcess]) -> Result<(), PortError> {
    // Hold every verified handle through termination so a recycled PID cannot change the target.
    let targets = collect(directory, Some(approved))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    for (info, process) in &targets {
        if let Err(e) = unsafe { TerminateProcess(**process, 1) } {
            if unsafe { WaitForSingleObject(**process, 0) } != WAIT_OBJECT_0 {
                return Err(PortError::Platform(format!(
                    "无法停止 PHP 进程 {}，请手动关闭后重试。{e}",
                    info.pid
                )));
            }
        }
    }
    for (info, process) in targets {
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .as_millis() as u32;
        match unsafe { WaitForSingleObject(*process, timeout) } {
            WAIT_OBJECT_0 => {}
            WAIT_TIMEOUT => {
                return Err(PortError::Platform(format!(
                    "等待 PHP 进程 {} 退出超时，请手动关闭后重试。",
                    info.pid
                )))
            }
            _ => {
                return Err(PortError::Platform(format!(
                    "无法确认 PHP 进程 {} 是否已退出，请重试。",
                    info.pid
                )))
            }
        }
    }
    if !list(directory)?.is_empty() {
        return Err(PortError::PhpProcessesChanged);
    }
    Ok(())
}

#[cfg(test)]
#[path = "php_processes_tests.rs"]
mod tests;
