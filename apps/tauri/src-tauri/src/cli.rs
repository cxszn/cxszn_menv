#![cfg_attr(windows, windows_subsystem = "console")]

fn main() {
    if let Some(exit_code) = cxszn_menv_tauri_lib::run_php_shim_if_invoked() {
        std::process::exit(exit_code);
    }
    if let Some(exit_code) = cxszn_menv_tauri_lib::run_native_cli_if_requested() {
        std::process::exit(exit_code);
    }
    if std::env::args_os().nth(1).is_none() {
        #[cfg(windows)]
        let desktop = cxszn_menv_core::windows::catalog::client_desktop_executable()
            .map_err(std::io::Error::other);
        #[cfg(not(windows))]
        let desktop = std::env::current_exe().map(|path| path.with_file_name("MEnv.exe"));
        let launched = desktop.and_then(|path| std::process::Command::new(path).spawn());
        match launched {
            Ok(_) => return,
            Err(error) => eprintln!("Could not open MEnv.exe: {error}"),
        }
    }
    eprintln!("Use cxszn-menv.exe <command> --json, or open MEnv.exe for the desktop app.");
    std::process::exit(2);
}
