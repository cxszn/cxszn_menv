use super::*;
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv php server {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("php.exe"), b"not a program").unwrap();
        Self(root)
    }

    fn log(&self) -> PathBuf {
        self.0.join(r"logs\php-server\test.log")
    }

    fn child(&self) -> PhpServer {
        let exe = std::env::current_exe().unwrap();
        spawn(
            exe.to_str().unwrap(),
            "--exact php_server::tests::listener_child --skip menv-listener-child",
            self.0.to_str().unwrap(),
            open_log(&self.log()).unwrap(),
            None,
        )
        .unwrap()
    }

    fn ready_child(&self) -> (PhpServer, u16) {
        let child = self.child();
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            if let Some(row) = loopback_listeners()
                .unwrap()
                .iter()
                .find(|r| r.dwOwningPid == child.pid())
            {
                return (child, u16::from_be(row.dwLocalPort as u16));
            }
            assert!(
                !child.exited(20).unwrap() && Instant::now() < deadline,
                "test listener did not bind"
            );
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn listener_child() {
    if !std::env::args().any(|arg| arg == "menv-listener-child") {
        return;
    }
    assert!(std::env::var_os("PHPRC").is_none());
    assert!(std::env::var_os("PHP_CLI_SERVER_WORKERS").is_none());
    assert_eq!(std::env::var_os("PHP_INI_SCAN_DIR"), Some(OsString::new()));
    // Let the child own its port from the first bind, including in parallel test runs.
    let _listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    std::thread::sleep(Duration::from_secs(20));
}

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn recommendation_skips_ports_reserved_by_stopped_websites() {
    let first = suggest_port().unwrap();
    let second = suggest_port_excluding([first]).unwrap();
    assert_ne!(first, second);
    TcpListener::bind((Ipv4Addr::LOCALHOST, second)).unwrap();
}

#[test]
fn recommendation_skips_browser_blocked_ports() {
    let next = suggest_port_excluding(8000..10080).unwrap();
    assert!(next > 10080);
}

#[test]
fn suggested_port_skips_a_listener_and_is_released_for_start() {
    let first = suggest_port().unwrap();
    assert!(first >= 8000);
    let _listener = TcpListener::bind((Ipv4Addr::LOCALHOST, first)).unwrap();
    let next = suggest_port().unwrap();
    assert!(next >= 8000);
    assert_ne!(next, first);
    TcpListener::bind((Ipv4Addr::LOCALHOST, next)).unwrap();
}

#[test]
fn docroot_normalizes_separators_current_directory_case_and_short_names() {
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;

    let f = Fixture::new();
    let root = f.0.join("My Public Directory");
    fs::create_dir(&root).unwrap();
    let canonical = normalized_docroot(&root).unwrap();
    assert!(!canonical.to_str().unwrap().starts_with(r"\\?\"));
    let selected = format!(
        "{}/./my public directory///",
        f.0.to_string_lossy().replace('\\', "/")
    );
    assert_eq!(normalized_docroot(Path::new(&selected)).unwrap(), canonical);
    assert_eq!(
        normalized_docroot(&root.canonicalize().unwrap()).unwrap(),
        canonical
    );

    let mut buffer = [0u16; 1024];
    let length = unsafe { GetShortPathNameW(&HSTRING::from(root.as_os_str()), Some(&mut buffer)) };
    assert!(length > 0 && (length as usize) < buffer.len());
    let short = PathBuf::from(String::from_utf16(&buffer[..length as usize]).unwrap());
    assert_eq!(normalized_docroot(&short).unwrap(), canonical);
    assert!(directories_overlap(&short.join("not created"), &root).unwrap());
}

#[test]
fn an_unmounted_runtime_drive_does_not_block_independent_websites() {
    let drives = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    let Some(name) = (b'A'..=b'Z')
        .rev()
        .find(|d| drives & (1 << (d - b'A')) == 0)
    else {
        return;
    };
    let offline = PathBuf::from(format!(r"{}:\php\8.5.14", char::from(name)));
    let f = Fixture::new();
    assert!(normalized_docroot(&offline).is_err());
    assert!(!directories_overlap(&f.0, &offline).unwrap());
    assert!(directories_overlap(&offline, &offline.join("site")).unwrap());
}

#[test]
fn docroot_rejects_unsafe_or_absent_paths_and_overlap_respects_boundaries() {
    let f = Fixture::new();
    let root = f.0.ancestors().last().unwrap();
    for bad in [
        root.to_path_buf(),
        PathBuf::from(r"\\example.invalid\share\public"),
        PathBuf::from(r"\\?\UNC\example.invalid\share\public"),
        f.0.join(r"..\outside"),
        f.0.join("bad\"arg"),
        f.0.join("absent"),
        f.0.join("php.exe"),
    ] {
        assert!(matches!(
            normalized_docroot(&bad),
            Err(PortError::InvalidPath(_))
        ));
    }
    let missing = f.0.join(r"Not Created\Child");
    assert!(directories_overlap(root, &missing).unwrap());
    assert!(directories_overlap(&missing, &f.0.join("not created")).unwrap());
    assert!(directories_overlap(&f.0, &missing).unwrap());
    assert!(directories_overlap(&f.0.join(r"php.exe\formerly-a-folder"), &f.0).unwrap());
    assert!(!directories_overlap(&missing, &f.0.join("Not Created Elsewhere")).unwrap());
}

#[test]
fn directory_containment_distinguishes_direction_and_sibling_ini() {
    let f = Fixture::new();
    let public = f.0.join("Public");
    fs::create_dir(&public).unwrap();
    let ini = f.0.join("config.ini");
    fs::write(&ini, "").unwrap();
    assert!(contains_directory(&f.0, &public).unwrap());
    assert!(!contains_directory(&public, &f.0).unwrap());
    assert!(!contains_directory(&public, &ini).unwrap());
    assert!(contains_directory(&public, &f.0.join(r"public\inside.ini")).unwrap());
}

#[test]
fn reparse_ancestors_are_rejected_even_if_the_tail_is_missing() {
    let f = Fixture::new();
    let target = f.0.join("public");
    fs::create_dir(&target).unwrap();
    let link = f.0.join("alias");
    let powershell = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let output = std::process::Command::new(powershell)
        .args([
            "-NoProfile", "-NonInteractive", "-Command",
            "New-Item -ItemType Junction -Path $env:MENV_TEST_LINK -Target $env:MENV_TEST_TARGET -ErrorAction Stop",
        ])
        .env("MENV_TEST_LINK", &link)
        .env("MENV_TEST_TARGET", &target)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let selected = normalized_docroot(&link);
    let overlap = directories_overlap(&target, &link.join("absent"));
    fs::write(target.join("site.ini"), "").unwrap();
    let linked_ini = open_start_file(&link.join("site.ini"), ".ini", "invalid ini");
    fs::remove_dir(link).unwrap();
    assert!(matches!(selected, Err(PortError::InvalidPath(_))));
    assert!(matches!(overlap, Err(PortError::InvalidPath(_))));
    assert!(matches!(linked_ini, Err(PortError::InvalidPath(_))));
}

#[test]
fn occupied_port_is_reported_without_replacing_the_listener_or_log() {
    let f = Fixture::new();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let result = start(&f.0.join("php.exe"), &f.0, port, &f.log());
    assert_eq!(result.err(), Some(PortError::PhpServerPortInUse(port)));
    assert!(listening(port, std::process::id()).unwrap());
    let log = fs::read_to_string(f.log()).unwrap();
    assert!(log.contains("已被占用"));
    assert!(open_log(&f.log()).is_err());
    assert_eq!(fs::read_to_string(f.log()).unwrap(), log);
}

#[test]
fn port_check_rejects_blocked_and_occupied_ports_and_releases_available_ports() {
    assert!(matches!(
        check_port_available(10080),
        Err(PortError::InvalidPath(_))
    ));
    let port = free_port();
    check_port_available(port).unwrap();
    let _listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    assert_eq!(
        check_port_available(port),
        Err(PortError::PhpServerPortInUse(port))
    );
}

#[test]
fn invalid_paths_and_reserved_ports_never_launch() {
    let f = Fixture::new();
    for (index, (exe, root, port)) in [
        (f.0.join("php.exe"), f.0.clone(), 1023),
        (f.0.join("php.exe"), f.0.clone(), 6666),
        (f.0.join("php.exe"), f.0.clone(), 10080),
        (f.0.join("php.exe"), PathBuf::from("relative"), 8080),
        (f.0.join("php.exe"), f.0.join("bad\"arg"), 8080),
        (
            f.0.join("php.exe"),
            f.0.ancestors().last().unwrap().into(),
            8080,
        ),
        (f.0.join("php.exe"), f.0.join("php.exe"), 8080),
        (std::env::current_exe().unwrap(), f.0.clone(), 8080),
    ]
    .into_iter()
    .enumerate()
    {
        let log = f.log().with_file_name(format!("{index}.log"));
        assert!(matches!(
            start(&exe, &root, port, &log),
            Err(PortError::InvalidPath(_))
        ));
    }
}

#[test]
fn configured_server_uses_only_the_selected_ini_and_framework_router() {
    let root = r"C:\Local Projects\项目 & 网站\public";
    let ini = r"C:\Local Projects\项目 & 网站\site.ini";
    let router = r"C:\Local Projects\项目 & 网站\vendor\laravel\framework\src\Illuminate\Foundation\resources\server.php";
    assert_eq!(
        server_args(root, 8080, None, None),
        format!(r#"-n -S 127.0.0.1:8080 -t "{root}""#)
    );
    assert_eq!(
        server_args(root, 8080, Some(ini), Some(router)),
        format!(r#"-c "{ini}" -S 127.0.0.1:8080 -t "{root}" "{router}""#)
    );
}

#[test]
fn server_environment_filters_php_overrides_case_insensitively() {
    let vars = [
        ("pHpRc", r"C:\other.ini"),
        ("php_ini_scan_dir", r"C:\extra"),
        ("Php_Cli_Server_Workers", "4"),
        ("Path", r"C:\工具"),
    ];
    let block = server_environment(vars.map(|(key, value)| (key.into(), value.into())), None);
    assert_eq!(
        String::from_utf16(&block).unwrap(),
        "Path=C:\\工具\0PHP_INI_SCAN_DIR=\0\0"
    );
}

#[test]
fn imagick_settings_are_local_to_the_server_and_never_override_path() {
    let vars = [
        ("Path", r"C:\工具"),
        ("magick_coder_module_path", "unrelated"),
        ("MENV_IMAGICK_DIR", "unrelated"),
        ("MAGICK_HOME", "unrelated"),
    ];
    let location = Path::new(r"D:\PHP 测试\ext\menv-imagick");
    let vars = vars.map(|(name, value)| (name.into(), value.into()));
    let env = String::from_utf16(&server_environment(vars.clone(), Some(location))).unwrap();
    assert!(env.contains("Path=C:\\工具\0") && !env.contains("unrelated"));
    for key in [
        "MENV_IMAGICK_DIR",
        "MAGICK_CODER_MODULE_PATH",
        "MAGICK_FILTER_MODULE_PATH",
        "MAGICK_HOME",
    ] {
        assert!(env.contains(&format!("{key}={}\0", location.display())));
    }
    let ordinary = String::from_utf16(&server_environment(vars, None)).unwrap();
    assert!(ordinary.contains("MAGICK_HOME=unrelated\0"));
}

#[test]
fn configured_server_rejects_missing_ini_nonfiles_and_custom_router_before_launch() {
    let f = Fixture::new();
    let exe = f.0.join("php.exe");
    let ini_directory = f.0.join("directory.ini");
    fs::create_dir(&ini_directory).unwrap();
    let other_file = f.0.join("server.php");
    fs::write(&other_file, "<?php").unwrap();
    let missing_ini = f.0.join("missing.ini");
    let missing_router =
        f.0.join(r"vendor\laravel\framework\src\Illuminate\Foundation\resources\server.php");
    let port = free_port();
    for (index, (ini, router)) in [
        (Some(missing_ini.as_path()), None),
        (Some(Path::new("site.ini")), None),
        (Some(ini_directory.as_path()), None),
        (Some(other_file.as_path()), None),
        (None, Some(other_file.as_path())),
        (None, Some(missing_router.as_path())),
    ]
    .into_iter()
    .enumerate()
    {
        let log = f.log().with_file_name(format!("configured-{index}.log"));
        assert!(matches!(
            start_configured(&exe, &f.0, port, &log, ini, router),
            Err(PortError::InvalidPath(_))
        ));
    }
}

#[test]
fn selected_ini_is_held_for_startup_and_framework_router_can_launch() {
    let f = Fixture::new();
    let ini = f.0.join("site.INI");
    fs::write(&ini, "").unwrap();
    let (_, held_ini) = open_start_file(&ini, ".ini", "invalid ini").unwrap();
    assert!(fs::remove_file(&ini).is_err());
    drop(held_ini);

    let router =
        f.0.join(r"vendor\laravel\framework\src\Illuminate\Foundation\resources\server.php");
    fs::create_dir_all(router.parent().unwrap()).unwrap();
    fs::write(&router, "<?php").unwrap();
    let result = start_configured(
        &f.0.join("php.exe"),
        &f.0,
        free_port(),
        &f.log(),
        Some(&ini),
        Some(&router),
    );
    // The fixture executable is not a program, so CreateProcessW must reject it.
    assert!(
        matches!(result, Err(PortError::Platform(message)) if message.contains("无法启动受控的 PHP 服务进程"))
    );
    fs::remove_file(ini).unwrap();
}

#[test]
fn startup_exit_is_diagnosed_without_raw_arguments_or_output() {
    let f = Fixture::new();
    let exe = f.0.join("php.exe");
    fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    // The test harness rejects PHP's argv and exits before any listener can appear.
    let result = start(&exe, &f.0, free_port(), &f.log());
    assert!(matches!(result, Err(PortError::Platform(_))));
    let log = fs::read_to_string(f.log()).unwrap();
    assert!(log.contains("退出码"));
    assert!(!log.contains("platform operation failed"));
    assert!(!log.contains("menv php server"));
    assert!(!log.contains("-S"));
}

#[test]
fn readiness_requires_the_child_pid_and_stop_releases_the_port() {
    let f = Fixture::new();
    let (mut child, port) = f.ready_child();
    child.wait_ready(port, Duration::from_secs(4)).unwrap();
    assert!(child.is_running().unwrap());
    assert!(listening(port, child.pid()).unwrap());
    assert_eq!(
        listening(port, std::process::id()),
        Err(PortError::PhpServerPortInUse(port))
    );
    child.stop().unwrap();
    child.stop().unwrap();
    assert!(!child.is_running().unwrap());
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
}

#[test]
fn startup_timeout_and_drop_reap_only_the_test_process() {
    let f = Fixture::new();
    let (child, port) = f.ready_child();
    child.wait_ready(port, Duration::from_secs(4)).unwrap();
    let process = child.process.try_clone().unwrap();
    let error = child
        .wait_ready(free_port(), Duration::from_millis(40))
        .unwrap_err();
    assert!(error.to_string().contains("超时"));
    drop(child);
    assert_eq!(
        unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 2000) },
        WAIT_OBJECT_0
    );
    TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
}

#[test]
fn unexpected_exit_is_observed_and_logged_once() {
    let f = Fixture::new();
    let mut child = f.child();
    let process = HANDLE(child.process.as_raw_handle());
    unsafe { TerminateProcess(process, 73) }.unwrap();
    assert_eq!(unsafe { WaitForSingleObject(process, 2000) }, WAIT_OBJECT_0);
    assert!(!child.is_running().unwrap());
    assert!(!child.is_running().unwrap());
    let log = fs::read_to_string(f.log()).unwrap();
    assert_eq!(log.matches("73").count(), 1);
}
