use super::*;
use std::io::Write;

fn fixture() -> &'static str {
    r#"{
        "version":"8.3.26",
        "zts":true,
        "architecture":"x64",
        "compiler":"Visual C++ 2019",
        "extension_build":"API20230831,TS,VS16",
        "zend_extension_build":"API420230831,TS,VS16",
        "modules":{"Core":"8.3.26","Zend OPcache":"8.3.26","PDO":""}
    }"#
}

#[test]
fn parses_build_and_modules_without_returning_startup_output() {
    let json = fixture().replace('\n', "");
    let output = format!("private path\r\n{OUTPUT_MARKER}{json}\r\n");
    let probe = parse_output(output.as_bytes(), false).unwrap();
    assert_eq!(probe.version, "8.3.26");
    assert_eq!(probe.thread_safety, PhpThreadSafety::Ts);
    assert_eq!(probe.architecture, Architecture::X64);
    assert_eq!(probe.extension_build, "API20230831,TS,VS16");
    assert_eq!(probe.zend_extension_build, "API420230831,TS,VS16");
    assert_eq!(probe.compiler, "Visual C++ 2019");
    assert_eq!(probe.modules["opcache"], "8.3.26");
    assert_eq!(probe.modules["pdo"], "");
    assert!(probe.had_startup_diagnostics);
    assert!(!format!("{probe:?}").contains("private path"));
}

#[test]
fn rejects_missing_or_ambiguous_result_without_exposing_stdout() {
    let invalid = format!("{OUTPUT_MARKER}private path\n");
    assert!(parse_output(invalid.as_bytes(), false)
        .is_err_and(|error| { !error.to_string().contains("private path") }));
    let duplicate = format!("{OUTPUT_MARKER}{{}}\n{OUTPUT_MARKER}{{}}\n");
    assert!(parse_output(duplicate.as_bytes(), false).is_err());
}

#[test]
fn rejects_relative_php_and_missing_explicit_ini_before_spawning() {
    let absent = std::env::temp_dir()
        .join(format!("menv-missing-php-extension-{}", std::process::id()))
        .join("php.ini");
    assert!(matches!(
        probe(Path::new("php.exe"), None),
        Err(PortError::InvalidPath(_))
    ));
    assert!(matches!(probe_ini(&absent), Err(PortError::InvalidPath(_))));
}

#[test]
fn diagnostic_process_is_limited_and_never_returns_raw_errors() {
    const MODE: &str = "MENV_EXTENSION_PROBE_TEST_MODE";
    if let Some(mode) = std::env::var_os(MODE) {
        if mode == "timeout" {
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        if mode == "output" {
            let _ = std::io::stderr().write_all(&vec![b'x'; MAX_STREAM_BYTES + 1]);
            return;
        }
        eprintln!("private child diagnostic");
        std::process::exit(42);
    }
    let command = |mode| {
        let mut command = background_command(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "php_extension_probe::tests::diagnostic_process_is_limited_and_never_returns_raw_errors",
                "--nocapture",
            ])
            .env(MODE, mode);
        command
    };
    assert_eq!(
        bounded_output(&mut command("output"), PROBE_TIMEOUT),
        Err(output_limit())
    );
    assert_eq!(
        bounded_output(&mut command("timeout"), Duration::from_millis(250)),
        Err(PortError::ProbeTimeout)
    );
    assert!(bounded_output(&mut command("ini-error"), PROBE_TIMEOUT)
        .is_err_and(|error| !error.to_string().contains("private child diagnostic")));
}
