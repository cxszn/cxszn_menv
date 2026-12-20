//! A loopback-only PHP development server owned by this desktop session.
use crate::path::validate_local_windows_path;
use crate::php_ini::{ensure_no_reparse, local_path};
use cxszn_menv_domain::is_blocked_web_port;
use cxszn_menv_ports::PortError;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::AF_INET;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{
    CreateProcessW, GetExitCodeProcess, ResumeThread, TerminateProcess, WaitForSingleObject,
    CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
    STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::CharUpperBuffW;

fn absolute_directory_path(path: &Path) -> Result<PathBuf, PortError> {
    let raw = path
        .to_str()
        .filter(|raw| raw.trim() == *raw)
        .ok_or_else(|| PortError::InvalidPath("目录路径无效。".into()))?;
    let raw = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let path = validate_local_windows_path(Path::new(raw))?;
    let mut absolute = PathBuf::from(&path[..3]);
    for part in path[3..]
        .split('\\')
        .filter(|part| !matches!(*part, "" | "."))
    {
        if part.ends_with([' ', '.']) || part.contains([':', '\0', '"', '<', '>', '|', '*', '?']) {
            return Err(PortError::InvalidPath("目录路径包含不允许的字符。".into()));
        }
        absolute.push(part);
    }
    Ok(absolute)
}

fn canonical_directory(path: &Path, allow_missing: bool) -> Result<PathBuf, PortError> {
    let path = absolute_directory_path(path)?;
    if !allow_missing && path.parent().is_none() {
        return Err(PortError::InvalidPath(
            "网站根目录不能是磁盘根目录。".into(),
        ));
    }
    let ancestors: Vec<_> = path.ancestors().collect();
    let drive = *ancestors.last().unwrap();
    let drive_type = unsafe { GetDriveTypeW(&HSTRING::from(drive.as_os_str())) };
    // A manual registration can survive a disconnected drive. Compare its
    // absolute components, but never accept the offline volume as a site root.
    if allow_missing && drive_type == 1 {
        return Ok(path);
    }
    if !matches!(drive_type, 2 | 3 | 5 | 6) {
        return Err(PortError::InvalidPath("目录必须位于本地磁盘。".into()));
    }

    let mut existing = drive;
    for component in ancestors.into_iter().rev() {
        match fs::symlink_metadata(component) {
            Ok(metadata) if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 => {
                return Err(PortError::InvalidPath("目录路径不能包含重解析点。".into()));
            }
            Ok(metadata) if metadata.is_dir() => existing = component,
            Ok(_) if allow_missing => break,
            Ok(_) => return Err(PortError::InvalidPath("请选择有效的网站根目录。".into())),
            Err(error) if error.kind() == io::ErrorKind::NotFound && allow_missing => break,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Err(PortError::InvalidPath("网站根目录不存在。".into()));
            }
            Err(error) => return Err(PortError::Platform(format!("无法检查目录。{error}"))),
        }
    }
    let canonical = existing
        .canonicalize()
        .map_err(|error| PortError::Platform(format!("无法解析目录。{error}")))?;
    let mut canonical = absolute_directory_path(&canonical)?;
    let tail = path.strip_prefix(existing).unwrap();
    if !tail.as_os_str().is_empty() {
        canonical.push(tail);
    }
    Ok(canonical)
}

pub fn normalized_docroot(path: &Path) -> Result<PathBuf, PortError> {
    let path = canonical_directory(path, false)?;
    if path.parent().is_none() {
        return Err(PortError::InvalidPath(
            "网站根目录不能是磁盘根目录。".into(),
        ));
    }
    Ok(path)
}

fn folded_path(path: &Path) -> Result<PathBuf, PortError> {
    let canonical = canonical_directory(path, true)?;
    let mut units: Vec<_> = canonical.as_os_str().encode_wide().collect();
    if unsafe { CharUpperBuffW(&mut units) } == 0 {
        return Err(PortError::Platform("无法比较目录路径。".into()));
    }
    Ok(PathBuf::from(OsString::from_wide(&units)))
}

pub fn contains_directory(parent: &Path, candidate: &Path) -> Result<bool, PortError> {
    Ok(folded_path(candidate)?.starts_with(folded_path(parent)?))
}

pub fn directories_overlap(a: &Path, b: &Path) -> Result<bool, PortError> {
    let a = folded_path(a)?;
    let b = folded_path(b)?;
    Ok(a.starts_with(&b) || b.starts_with(&a))
}

pub struct PhpServer {
    process: OwnedHandle,
    job: Option<OwnedHandle>,
    pid: u32,
    log: File,
}

fn log_error(e: std::io::Error) -> PortError {
    PortError::Platform(format!("无法写入 PHP 服务日志。{e}"))
}

fn open_log(path: &Path) -> Result<File, PortError> {
    let path = PathBuf::from(local_path(path)?);
    let directory = path.parent().unwrap();
    if !directory.ends_with(r"logs\php-server") || path.extension().is_none_or(|ext| ext != "log") {
        return Err(PortError::InvalidPath("PHP 服务日志路径无效。".into()));
    }
    ensure_no_reparse(&path, true)?;
    fs::create_dir_all(directory).map_err(log_error)?;
    ensure_no_reparse(directory, false)?;
    File::options()
        .create_new(true)
        .write(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .map_err(log_error)
}

pub fn start(
    executable: &Path,
    docroot: &Path,
    port: u16,
    log_path: &Path,
) -> Result<PhpServer, PortError> {
    start_configured(executable, docroot, port, log_path, None, None)
}

pub fn start_configured(
    executable: &Path,
    docroot: &Path,
    port: u16,
    log_path: &Path,
    ini: Option<&Path>,
    router: Option<&Path>,
) -> Result<PhpServer, PortError> {
    let mut log = open_log(log_path)?;
    let result = (|| {
        let exe = local_path(executable)?;
        let root = normalized_docroot(docroot)?;
        let root = root.to_str().unwrap();
        if exe.contains('"') {
            return Err(PortError::InvalidPath("路径中不能包含双引号。".into()));
        }
        ensure_no_reparse(executable, false)?;
        if executable
            .file_name()
            .is_none_or(|n| !n.eq_ignore_ascii_case("php.exe"))
            || !executable.is_file()
        {
            return Err(PortError::InvalidPath("请选择本地 php.exe。".into()));
        }
        // Keep the selected files open until readiness so PHP can open the explicit ini.
        let ini = ini
            .map(|path| open_start_file(path, ".ini", "无法读取选定的本地 .ini 文件。"))
            .transpose()?;
        let router = router
            .map(|path| {
                open_start_file(
                    path,
                    r"\vendor\laravel\framework\src\illuminate\foundation\resources\server.php",
                    "无法读取 Laravel 框架的本地开发路由文件。",
                )
            })
            .transpose()?;
        check_port_available(port)?;
        let args = server_args(
            root,
            port,
            ini.as_ref().map(|(path, _)| path.as_str()),
            router.as_ref().map(|(path, _)| path.as_str()),
        );
        let imagick = if ini.is_some() {
            crate::php_extensions::verified_imagick_directory(executable)?
        } else {
            None
        };
        let server = spawn(
            &exe,
            &args,
            root,
            log.try_clone().map_err(log_error)?,
            imagick.as_deref(),
        )?;
        server.wait_ready(port, Duration::from_secs(5))?;
        writeln!(log, "已确认 PHP 服务进程正在本机监听。").map_err(log_error)?;
        Ok(server)
    })();
    if let Err(error) = &result {
        match error {
            PortError::Platform(reason) | PortError::InvalidPath(reason) => {
                writeln!(log, "启动失败。{reason}")
            }
            _ => writeln!(log, "启动失败。{error}"),
        }
        .map_err(log_error)?;
    }
    result
}

fn open_start_file(path: &Path, suffix: &str, reason: &str) -> Result<(String, File), PortError> {
    let invalid = || PortError::InvalidPath(reason.into());
    let path = local_path(path).map_err(|_| invalid())?;
    if path.contains('"') || !path.to_ascii_lowercase().ends_with(suffix) {
        return Err(invalid());
    }
    let drive = unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) };
    if !matches!(drive, 2 | 3 | 5 | 6) {
        return Err(invalid());
    }
    ensure_no_reparse(Path::new(&path), true).map_err(|_| invalid())?;
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&path)
        .map_err(|_| invalid())?;
    let metadata = file.metadata().map_err(|_| invalid())?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(invalid());
    }
    Ok((path, file))
}

fn server_args(root: &str, port: u16, ini: Option<&str>, router: Option<&str>) -> String {
    let mut args = match ini {
        Some(ini) => format!(r#"-c "{ini}""#),
        None => "-n".into(),
    };
    args.push_str(&format!(r#" -S 127.0.0.1:{port} -t "{root}""#));
    if let Some(router) = router {
        args.push_str(&format!(r#" "{router}""#));
    }
    args
}

fn server_environment(
    vars: impl IntoIterator<Item = (OsString, OsString)>,
    imagick: Option<&Path>,
) -> Vec<u16> {
    use crate::php_extension_probe::IMAGICK_ENV;
    let mut vars: Vec<_> = vars
        .into_iter()
        .filter(|(key, _)| {
            ![
                "PHPRC",
                "PHP_INI_SCAN_DIR",
                "PHP_CLI_SERVER_WORKERS",
                "MENV_IMAGICK_DIR",
            ]
            .iter()
            .any(|name| key.eq_ignore_ascii_case(name))
                && !(imagick.is_some()
                    && IMAGICK_ENV
                        .iter()
                        .any(|name| key.eq_ignore_ascii_case(name)))
        })
        .collect();
    // An empty scan directory also disables PHP's built-in directory scan.
    vars.push(("PHP_INI_SCAN_DIR".into(), OsString::new()));
    if let Some(directory) = imagick {
        vars.extend(IMAGICK_ENV.map(|key| (key.into(), directory.as_os_str().to_owned())));
    }
    vars.sort_by_cached_key(|(key, _)| {
        let mut units: Vec<_> = key.encode_wide().collect();
        unsafe { CharUpperBuffW(&mut units) };
        units
    });
    let mut block = Vec::new();
    for (key, value) in vars {
        block.extend(key.encode_wide());
        block.push('=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

fn startup_error(e: windows::core::Error) -> PortError {
    PortError::Platform(format!("无法启动受控的 PHP 服务进程。{e}"))
}

fn spawn(
    exe: &str,
    args: &str,
    cwd: &str,
    log: File,
    imagick: Option<&Path>,
) -> Result<PhpServer, PortError> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut info = PROCESS_INFORMATION::default();
    let mut command = format!("\"{exe}\" {args}\0")
        .encode_utf16()
        .collect::<Vec<_>>();
    let environment = server_environment(std::env::vars_os(), imagick);
    // Bind the suspended process before it can execute PHP or create descendants.
    unsafe {
        let raw_job = CreateJobObjectW(None, PCWSTR::null()).map_err(startup_error)?;
        let job = OwnedHandle::from_raw_handle(raw_job.0);
        SetInformationJobObject(
            raw_job,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            size_of_val(&limits) as u32,
        )
        .map_err(startup_error)?;
        CreateProcessW(
            &HSTRING::from(exe),
            Some(PWSTR(command.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW | CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
            Some(environment.as_ptr().cast()),
            &HSTRING::from(cwd),
            &startup,
            &mut info,
        )
        .map_err(startup_error)?;
        let process = OwnedHandle::from_raw_handle(info.hProcess.0);
        let _thread = OwnedHandle::from_raw_handle(info.hThread.0);
        if let Err(e) = AssignProcessToJobObject(raw_job, info.hProcess) {
            TerminateProcess(info.hProcess, 1).map_err(startup_error)?;
            return Err(startup_error(e));
        }
        if ResumeThread(info.hThread) == u32::MAX {
            return Err(startup_error(windows::core::Error::from_win32()));
        }
        Ok(PhpServer {
            process,
            job: Some(job),
            pid: info.dwProcessId,
            log,
        })
    }
}

fn loopback_listeners() -> Result<Vec<MIB_TCPROW_OWNER_PID>, PortError> {
    let mut data = vec![0u32; 1024];
    loop {
        let mut bytes = size_of_val(data.as_slice()) as u32;
        let status = unsafe {
            GetExtendedTcpTable(
                Some(data.as_mut_ptr().cast()),
                &mut bytes,
                false,
                AF_INET.0.into(),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER.0 {
            data.resize(bytes.div_ceil(4) as usize, 0);
            continue;
        }
        if status != 0 {
            return Err(PortError::Platform(format!(
                "无法核对本机监听端口。错误码 {status}。"
            )));
        }
        break;
    }
    let count = data[0] as usize;
    let offset = std::mem::offset_of!(MIB_TCPTABLE_OWNER_PID, table);
    if count * size_of::<MIB_TCPROW_OWNER_PID>() + offset > size_of_val(data.as_slice()) {
        return Err(PortError::Platform("本机端口信息不完整。".into()));
    }
    // The table and its variable-length array both have DWORD alignment.
    let rows = unsafe {
        std::slice::from_raw_parts(
            data.as_ptr()
                .byte_add(offset)
                .cast::<MIB_TCPROW_OWNER_PID>(),
            count,
        )
    };
    Ok(rows
        .iter()
        .copied()
        .filter(|row| matches!(row.dwLocalAddr.to_ne_bytes(), [0, 0, 0, 0] | [127, 0, 0, 1]))
        .collect())
}

pub fn check_port_available(port: u16) -> Result<(), PortError> {
    if port < 1024 {
        return Err(PortError::InvalidPath("端口应为 1024–65535。".into()));
    }
    if is_blocked_web_port(port) {
        return Err(PortError::InvalidPath(
            "浏览器限制了此端口，请更换端口。".into(),
        ));
    }
    listening(port, 0)?;
    TcpListener::bind((Ipv4Addr::LOCALHOST, port))
        .map(drop)
        .map_err(|error| match error.kind() {
            io::ErrorKind::AddrInUse => PortError::PhpServerPortInUse(port),
            _ => PortError::Platform(format!("无法绑定本地端口 {port}。{error}")),
        })
}

pub fn suggest_port() -> Result<u16, PortError> {
    suggest_port_excluding([])
}

pub fn suggest_port_excluding(reserved: impl IntoIterator<Item = u16>) -> Result<u16, PortError> {
    let occupied: HashSet<_> = loopback_listeners()?
        .into_iter()
        .map(|row| u16::from_be(row.dwLocalPort as u16))
        .chain(reserved)
        .collect();
    for port in (8000..=u16::MAX)
        .filter(|port| !is_blocked_web_port(*port) && !occupied.contains(port))
        .take(16)
    {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(_) => return Ok(port),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::AddrInUse | io::ErrorKind::PermissionDenied
                ) => {}
            Err(error) => return Err(port_suggestion_error(error)),
        }
    }
    // shortcut: ask Windows for a free port after 16 candidates, expand only if sequential suggestions are required.
    for _ in 0..16 {
        let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .and_then(|listener| listener.local_addr())
            .map_err(port_suggestion_error)?
            .port();
        if port >= 1024 && !is_blocked_web_port(port) && !occupied.contains(&port) {
            return Ok(port);
        }
    }
    Err(PortError::Platform(
        "未找到空闲端口，请手动选择其他端口。".into(),
    ))
}

fn port_suggestion_error(error: io::Error) -> PortError {
    PortError::Platform(format!("无法建议本机监听端口。{error}"))
}

// IPv4 listeners only. A wildcard or another owner must never count as our server.
fn listening(port: u16, pid: u32) -> Result<bool, PortError> {
    let mut found = false;
    for row in loopback_listeners()? {
        if u16::from_be(row.dwLocalPort as u16) != port {
            continue;
        }
        let address = row.dwLocalAddr.to_ne_bytes();
        if address == [0; 4] || row.dwOwningPid != pid {
            return Err(PortError::PhpServerPortInUse(port));
        }
        found = true;
    }
    Ok(found)
}

impl PhpServer {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    fn exited(&self, timeout_ms: u32) -> Result<bool, PortError> {
        match unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), timeout_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(PortError::Platform("无法确认 PHP 服务进程状态。".into())),
        }
    }

    fn exit_code(&self) -> Result<u32, PortError> {
        let mut code = 0;
        unsafe { GetExitCodeProcess(HANDLE(self.process.as_raw_handle()), &mut code) }
            .map_err(|e| PortError::Platform(format!("无法读取 PHP 服务退出码。{e}")))?;
        Ok(code)
    }

    fn wait_ready(&self, port: u16, timeout: Duration) -> Result<(), PortError> {
        let deadline = Instant::now() + timeout;
        loop {
            let ready = listening(port, self.pid)?;
            if self.exited(if ready { 0 } else { 40 })? {
                return Err(PortError::Platform(format!(
                    "PHP 服务在启动时退出，退出码 {}。",
                    self.exit_code()?
                )));
            }
            if ready {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(PortError::Platform(
                    "等待 PHP 服务监听本机端口超时。".into(),
                ));
            }
        }
    }

    pub fn is_running(&mut self) -> Result<bool, PortError> {
        if self.job.is_none() {
            return Ok(false);
        }
        if !self.exited(0)? {
            return Ok(true);
        }
        let code = self.exit_code()?;
        self.job.take();
        writeln!(self.log, "PHP 服务进程已退出，退出码 {code}。").map_err(log_error)?;
        Ok(false)
    }

    pub fn stop(&mut self) -> Result<(), PortError> {
        if !self.is_running()? {
            return Ok(());
        }
        let job = HANDLE(self.job.as_ref().unwrap().as_raw_handle());
        unsafe { TerminateJobObject(job, 1) }
            .map_err(|e| PortError::Platform(format!("无法停止 PHP 服务，请重试。{e}")))?;
        if !self.exited(2000)? {
            return Err(PortError::Platform(
                "等待 PHP 服务停止超时，请重试。".into(),
            ));
        }
        self.job.take();
        writeln!(self.log, "PHP 服务已停止。").map_err(log_error)
    }
}

impl Drop for PhpServer {
    fn drop(&mut self) {
        // Closing the last job handle kills the whole tree, also on startup failure.
        if let Some(job) = self.job.take() {
            drop(job);
            let _ = self.exited(2000);
        }
    }
}

#[cfg(test)]
#[path = "php_server_tests.rs"]
mod tests;
