use crate::console::background_command;
use crate::php::{parse_architecture, parse_version};
use crate::php_ini::{ensure_no_reparse, local_path};
use cxszn_menv_domain::{Architecture, PhpThreadSafety};
use cxszn_menv_ports::PortError;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

const OUTPUT_MARKER: &str = "MENV_PHP_EXTENSIONS\t";
const MAX_STREAM_BYTES: usize = 64 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) const IMAGICK_ENV: [&str; 4] = [
    "MENV_IMAGICK_DIR",
    "MAGICK_CODER_MODULE_PATH",
    "MAGICK_FILTER_MODULE_PATH",
    "MAGICK_HOME",
];

pub(crate) fn configure_imagick(command: &mut Command, executable: &Path) -> Result<(), PortError> {
    if let Some(directory) = crate::php_extensions::verified_imagick_directory(executable)? {
        for key in IMAGICK_ENV {
            command.env(key, &directory);
        }
    } else if std::env::var_os("MENV_IMAGICK_DIR").is_some() {
        command.env_remove("MENV_IMAGICK_DIR");
    }
    Ok(())
}

const PROBE_SCRIPT: &str = r#"
$loaded = php_ini_loaded_file();
$scanned = php_ini_scanned_files();
if (!empty($scanned)) { exit(42); }
if (isset($argv[1])) {
    if ($loaded === false || strcasecmp(str_replace('/', '\\', $loaded), $argv[1]) !== 0) { exit(42); }
} elseif ($loaded !== false) {
    exit(42);
}
$modules = array();
foreach (array_merge(get_loaded_extensions(), get_loaded_extensions(true)) as $name) {
    $version = phpversion($name);
    $modules[$name] = $version === false ? '' : $version;
}
ob_start();
phpinfo(INFO_GENERAL);
$info = ob_get_clean();
$result = array('version' => PHP_VERSION, 'zts' => (bool) PHP_ZTS, 'modules' => $modules);
foreach (array('Architecture' => 'architecture', 'Compiler' => 'compiler',
               'PHP Extension Build' => 'extension_build', 'Zend Extension Build' => 'zend_extension_build') as $label => $key) {
    $result[$key] = preg_match('/^' . $label . ' => ([^\r\n]*)/m', $info, $match) ? trim($match[1]) : '';
}
echo "\nMENV_PHP_EXTENSIONS\t", json_encode($result), "\n";
"#;

// An extension can load successfully even when its image format modules cannot be found.
const IMAGE_CHECK: &str = r#"
if (!extension_loaded('imagick')) { exit(43); }
foreach (array('PNG', 'JPEG', 'GIF', 'WEBP') as $format) {
    $im = new Imagick();
    $im->newImage(3, 2, '#146f76');
    $im->setImageFormat($format);
    $check = new Imagick();
    $check->readImageBlob($im->getImageBlob());
    if ($check->getImageWidth() !== 3 || $check->getImageHeight() !== 2) { exit(43); }
}
"#;

#[derive(Debug, PartialEq, Eq)]
pub struct ExtensionProbe {
    pub version: String,
    pub thread_safety: PhpThreadSafety,
    pub architecture: Architecture,
    pub compiler: String,
    pub extension_build: String,
    pub zend_extension_build: String,
    pub modules: BTreeMap<String, String>,
    pub had_startup_diagnostics: bool,
}

/// Only pass a resolved configuration the user has explicitly chosen to load.
pub fn probe(executable: &Path, ini: Option<&Path>) -> Result<ExtensionProbe, PortError> {
    let (mut command, _executable) = probe_command(executable)?;
    let ini = ini.map(probe_ini).transpose()?;
    if let Some((path, _)) = &ini {
        configure_imagick(&mut command, executable)?;
        command.args(["-c", path]);
    } else {
        command.arg("-n");
    }
    finish_probe(
        &mut command,
        ini.as_ref().map(|(path, _)| path.as_str()),
        false,
    )
}

/// Verify a previously approved DLL without executing an installation's ini.
pub(crate) fn probe_dll(
    executable: &Path,
    directory: &Path,
    dll_name: &str,
    zend: bool,
) -> Result<ExtensionProbe, PortError> {
    let invalid = || PortError::InvalidPath("请选择本机 PHP 扩展 DLL。".into());
    let lower = dll_name.to_ascii_lowercase();
    lower
        .strip_prefix("php_")
        .and_then(|name| name.strip_suffix(".dll"))
        .filter(|name| {
            name.as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphanumeric)
        })
        .filter(|name| {
            name.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
        .ok_or_else(invalid)?;
    let directory = local_path(directory)?;
    let (_, _dll) = open_probe_file(&Path::new(&directory).join(dll_name), invalid)?;
    let (mut command, _executable) = probe_command(executable)?;
    let imagick = lower == "php_imagick.dll";
    if imagick {
        configure_imagick(&mut command, executable)?;
    }
    let key = if zend { "zend_extension" } else { "extension" };
    command.args([
        "-n",
        "-d",
        &format!("extension_dir=\"{directory}\""),
        "-d",
        &format!("{key}={dll_name}"),
    ]);
    finish_probe(&mut command, None, imagick)
}

fn probe_ini(path: &Path) -> Result<(String, File), PortError> {
    let invalid = || PortError::InvalidPath("无法读取已选定的本机 PHP 配置。".into());
    if !path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ini"))
    {
        return Err(invalid());
    }
    open_probe_file(path, invalid)
}

fn open_probe_file(
    path: &Path,
    invalid: impl Fn() -> PortError,
) -> Result<(String, File), PortError> {
    let path = local_path(path).map_err(|_| invalid())?;
    let drive = unsafe { GetDriveTypeW(&HSTRING::from(&path[..3])) };
    if !matches!(drive, 2 | 3 | 5 | 6) {
        return Err(invalid());
    }
    ensure_no_reparse(Path::new(&path), false).map_err(|_| invalid())?;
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

fn probe_command(executable: &Path) -> Result<(Command, File), PortError> {
    let invalid = || PortError::InvalidPath("请选择本机 php.exe。".into());
    if !executable
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("php.exe"))
    {
        return Err(invalid());
    }
    let (path, file) = open_probe_file(executable, invalid)?;
    let executable = Path::new(&path);
    let system = std::env::var_os("SystemRoot").ok_or_else(probe_failed)?;
    let mut command = background_command(executable);
    command
        .current_dir(executable.parent().ok_or_else(invalid)?)
        .env_clear()
        .env("SystemRoot", &system)
        .env("PATH", Path::new(&system).join("System32"))
        .env("PHP_INI_SCAN_DIR", "");
    Ok((command, file))
}

fn finish_probe(
    command: &mut Command,
    ini: Option<&str>,
    imagick: bool,
) -> Result<ExtensionProbe, PortError> {
    // Disable script hooks, log files and output transforms while inspecting modules.
    command.args([
        "-d",
        "auto_prepend_file=",
        "-d",
        "auto_append_file=",
        "-d",
        "opcache.preload=",
        "-d",
        "opcache.file_cache=",
        "-d",
        "opcache.enable_cli=0",
        "-d",
        "log_errors=0",
        "-d",
        "display_errors=stderr",
        "-d",
        "display_startup_errors=1",
        "-d",
        "error_reporting=-1",
        "-d",
        "html_errors=0",
        "-d",
        "output_buffering=0",
        "-d",
        "output_handler=",
        "-d",
        "zlib.output_compression=0",
        "-d",
        "disable_functions=",
        "-d",
        "register_argc_argv=1",
        "-r",
    ]);
    if imagick {
        command.arg(format!("{IMAGE_CHECK}{PROBE_SCRIPT}"));
    } else {
        command.arg(PROBE_SCRIPT);
    }
    command.arg("--");
    if let Some(ini) = ini {
        command.arg(ini);
    }
    let (stdout, stderr) = bounded_output(command, PROBE_TIMEOUT)?;
    parse_output(&stdout, !stderr.is_empty())
}

fn probe_failed() -> PortError {
    PortError::Platform("无法完成 PHP 扩展检查。".into())
}

fn output_limit() -> PortError {
    PortError::Platform("PHP 扩展检查输出超出限制。".into())
}

fn job() -> Result<OwnedHandle, PortError> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    unsafe {
        let handle = CreateJobObjectW(None, PCWSTR::null()).map_err(|_| probe_failed())?;
        let owned = OwnedHandle::from_raw_handle(handle.0);
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
        .map_err(|_| probe_failed())?;
        Ok(owned)
    }
}

fn bounded_output(
    command: &mut Command,
    timeout: Duration,
) -> Result<(Vec<u8>, Vec<u8>), PortError> {
    let deadline = Instant::now() + timeout;
    let mut job = Some(job()?);
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| probe_failed())?;
    // shortcut: trusted executables are associated immediately after spawn, switch to atomic job assignment if accepting untrusted executables.
    let assigned = unsafe {
        AssignProcessToJobObject(
            HANDLE(job.as_ref().unwrap().as_raw_handle()),
            HANDLE(child.as_raw_handle()),
        )
    };
    if assigned.is_err() && !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(probe_failed());
    }

    let stdout = read_stream(child.stdout.take().unwrap())?;
    let stderr = read_stream(child.stderr.take().unwrap())?;
    let mut out = None;
    let mut err = None;
    loop {
        if out.is_none() {
            out = receive_stream(&stdout)?;
        }
        if err.is_none() {
            err = receive_stream(&stderr)?;
        }
        if let Some(status) = child.try_wait().map_err(|_| probe_failed())? {
            drop(job.take());
            if status.code() == Some(42) {
                return Err(PortError::Platform("PHP 未按预期载入选定配置。".into()));
            }
            if status.code() == Some(43) {
                return Err(PortError::Platform(
                    "Imagick 图片读写校验失败，请检查配套运行库。".into(),
                ));
            }
            if !status.success() {
                return Err(probe_failed());
            }
            if let (Some(out), Some(err)) = (&mut out, &mut err) {
                return Ok((std::mem::take(out), std::mem::take(err)));
            }
        }
        if Instant::now() >= deadline {
            return Err(PortError::ProbeTimeout);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn read_stream(
    stream: impl Read + Send + 'static,
) -> Result<Receiver<Result<Vec<u8>, PortError>>, PortError> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .spawn(move || {
            let mut bytes = Vec::new();
            let result = stream
                .take(MAX_STREAM_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| probe_failed())
                .and_then(|_| {
                    if bytes.len() > MAX_STREAM_BYTES {
                        Err(output_limit())
                    } else {
                        Ok(bytes)
                    }
                });
            let _ = tx.send(result);
        })
        .map_err(|_| probe_failed())?;
    Ok(rx)
}

fn receive_stream(
    receiver: &Receiver<Result<Vec<u8>, PortError>>,
) -> Result<Option<Vec<u8>>, PortError> {
    match receiver.try_recv() {
        Ok(value) => value.map(Some),
        Err(mpsc::TryRecvError::Empty) => Ok(None),
        Err(mpsc::TryRecvError::Disconnected) => Err(probe_failed()),
    }
}

#[derive(Deserialize)]
struct Output {
    version: String,
    zts: bool,
    architecture: String,
    compiler: String,
    extension_build: String,
    zend_extension_build: String,
    modules: BTreeMap<String, String>,
}

fn parse_output(stdout: &[u8], mut had_diagnostics: bool) -> Result<ExtensionProbe, PortError> {
    let mut payload = None;
    for line in String::from_utf8_lossy(stdout).lines() {
        if let Some(json) = line.strip_prefix(OUTPUT_MARKER) {
            if payload.is_some() {
                return Err(probe_failed());
            }
            payload = Some(serde_json::from_str::<Output>(json).map_err(|_| probe_failed())?);
        } else if !line.trim().is_empty() {
            had_diagnostics = true;
        }
    }
    let payload = payload.ok_or_else(probe_failed)?;
    let version = parse_version(&format!("PHP {}", payload.version)).ok_or_else(probe_failed)?;
    let mut modules = BTreeMap::new();
    for (name, version) in payload.modules {
        let name = match name.to_ascii_lowercase().as_str() {
            "zend opcache" => "opcache".into(),
            name => name.to_owned(),
        };
        if !name.is_empty() && build_text(&name) {
            let value: &mut String = modules.entry(name).or_default();
            if value.is_empty() && build_text(&version) {
                *value = version;
            }
        }
    }
    if !modules.contains_key("core") {
        return Err(probe_failed());
    }
    let filter = |text: String| {
        if build_text(&text) {
            text
        } else {
            String::new()
        }
    };
    Ok(ExtensionProbe {
        version,
        thread_safety: if payload.zts {
            PhpThreadSafety::Ts
        } else {
            PhpThreadSafety::Nts
        },
        architecture: parse_architecture(&payload.architecture),
        compiler: filter(payload.compiler),
        extension_build: filter(payload.extension_build),
        zend_extension_build: filter(payload.zend_extension_build),
        modules,
        had_startup_diagnostics: had_diagnostics,
    })
}

fn build_text(value: &str) -> bool {
    value.len() <= 128
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(b, b' ' | b'-' | b'_' | b'+' | b'.' | b',' | b'(' | b')')
        })
}

#[cfg(test)]
#[path = "php_extension_probe_tests.rs"]
mod tests;
