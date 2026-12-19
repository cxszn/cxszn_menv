use cxszn_menv_ports::PortError;
use std::path::Path;
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows::Win32::UI::Shell::{
    FileOpenDialog, IFileOpenDialog, ShellExecuteW, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST,
    FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn local_service_url(port: u16) -> Result<String, PortError> {
    if port < 1024 || cxszn_menv_domain::is_blocked_web_port(port) {
        return Err(PortError::InvalidPath("本地服务端口超出范围。".into()));
    }
    Ok(format!("http://127.0.0.1:{port}/"))
}

/// Only the port from a running service can reach this adapter.
pub fn open_local_service(port: u16) -> Result<(), PortError> {
    let url = HSTRING::from(local_service_url(port)?);
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &url,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err(PortError::Platform(
            "无法启动默认浏览器，请检查浏览器设置。".into(),
        ));
    }
    Ok(())
}

/// The caller resolves the saved site by ID. Never accept an executable or a URL.
pub fn open_site_directory(path: &Path) -> Result<(), PortError> {
    let directory = crate::php_server::normalized_docroot(path)?;
    let target = HSTRING::from(directory.as_os_str());
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("explore"),
            &target,
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        return Err(PortError::Platform(
            "无法打开网站目录，请检查路径和权限。".into(),
        ));
    }
    Ok(())
}

pub fn choose_php_docroot(owner: isize) -> Result<Option<String>, PortError> {
    choose_site_path(owner, false)
}

pub fn choose_php_site_ini(owner: isize) -> Result<Option<String>, PortError> {
    choose_site_path(owner, true)
}

fn choose_site_path(owner: isize, ini: bool) -> Result<Option<String>, PortError> {
    // Both the dialog and its result must be released on the same STA thread.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
        .ok()
        .map_err(|e| PortError::Platform(format!("无法初始化选择器。{e}")))?;
    let selection = (|| -> windows::core::Result<Option<String>> {
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dialog.SetOptions(
                dialog.GetOptions()?
                    | if ini {
                        FOS_FILEMUSTEXIST
                    } else {
                        FOS_PICKFOLDERS
                    }
                    | FOS_FORCEFILESYSTEM
                    | FOS_PATHMUSTEXIST
                    | FOS_DONTADDTORECENT
                    | FOS_NOCHANGEDIR,
            )?;
            dialog.SetTitle(if ini {
                w!("选择网站独立 PHP 配置文件（.ini）")
            } else {
                w!("选择项目根目录")
            })?;
            if let Err(error) = dialog.Show(Some(HWND(owner as _))) {
                if error.code() == ERROR_CANCELLED.to_hresult() {
                    return Ok(None);
                }
                return Err(error);
            }
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast()));
            Ok(Some(path?))
        }
    })();
    unsafe { CoUninitialize() };
    selection
        .map_err(|e| PortError::Platform(format!("无法选择本机路径。{e}")))?
        .map(|path| {
            if ini && !path.to_ascii_lowercase().ends_with(".ini") {
                return Err(PortError::InvalidPath(
                    "请选择扩展名为 .ini 的文件。".into(),
                ));
            }
            crate::php_ini::local_path(Path::new(&path))
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_destination_is_only_an_unprivileged_loopback_port() {
        for port in [0, 80, 1023, 6000, 10080] {
            assert!(local_service_url(port).is_err());
        }
        for port in [1024, 8000, 65535] {
            assert_eq!(
                local_service_url(port).unwrap(),
                format!("http://127.0.0.1:{port}/")
            );
        }
    }
}
