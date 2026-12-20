//! The packaged PHAR was verified against the signed catalog at build time.
//! Pin its bytes in the launcher too, without making installed tools expire offline.
use crate::catalog::checked_client_executable;
use cxszn_menv_ports::PortError;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::Path;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
};

#[derive(Deserialize)]
pub(crate) struct ComposerRelease<'a> {
    size_bytes: u64,
    pub(crate) sha256: &'a str,
}

pub(crate) fn release() -> ComposerRelease<'static> {
    serde_json::from_str(include_str!(
        "../../../catalog/manifests/composer-official.json"
    ))
    .expect("embedded Composer release metadata")
}

pub(crate) fn verify_phar(path: &Path) -> Result<File, PortError> {
    checked_copy(path, release().sha256)
}

// A previous package may only be replaced or retired if it still matches its command record.
pub(crate) fn checked_copy(path: &Path, expected: &str) -> Result<File, PortError> {
    let invalid = || {
        PortError::InvalidPath(
            "Composer 组件缺失或已改变，请修复客户端后在环境管理中更新命令。".into(),
        )
    };
    let path = checked_client_executable(path).map_err(|_| invalid())?;
    if !path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("composer.phar"))
    {
        return Err(invalid());
    }
    let release = release();
    let mut file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(|_| invalid())?;
    let meta = file.metadata().map_err(|_| invalid())?;
    if !meta.is_file()
        || meta.len() > 8 * 1024 * 1024
        || (expected == release.sha256 && meta.len() != release.size_bytes)
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
    {
        return Err(invalid());
    }
    let mut digest = Sha256::new();
    let size =
        std::io::copy(&mut (&file).take(meta.len() + 1), &mut digest).map_err(|_| invalid())?;
    if size != meta.len() || format!("{:x}", digest.finalize()) != expected {
        return Err(invalid());
    }
    file.rewind().map_err(|_| invalid())?;
    Ok(file)
}

/// Only a user-invoked Composer command may load the version's own OpenSSL DLL.
pub(crate) fn prepare_openssl(
    command: &mut std::process::Command,
    target: &Path,
) -> Result<(), PortError> {
    let mut probe = crate::console::background_command(target);
    for (key, value) in command.get_envs() {
        if let Some(value) = value {
            probe.env(key, value);
        }
    }
    let result =
        crate::php::run_probe(probe.args(["-r", "exit(extension_loaded('openssl') ? 0 : 42);"]))?;
    match result.status.code() {
        Some(0) => return Ok(()),
        Some(42) => {}
        _ => {
            return Err(PortError::Platform(
                "无法检查此 PHP 的 OpenSSL 状态，请检查版本配置。".into(),
            ))
        }
    }
    let extension = target.with_file_name("ext").join("php_openssl.dll");
    let extension = checked_client_executable(&extension).map_err(|_| {
        PortError::InvalidPath(
            "Composer 需要 OpenSSL。请在对应 PHP 的扩展设置中启用或修复 openssl。".into(),
        )
    })?;
    command
        .arg("-d")
        .arg(format!("extension=\"{}\"", extension.display()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses_missing_wrong_name_and_tampered_composer() {
        let root = std::env::temp_dir().join(format!("menv-composer-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let phar = root.join("composer.phar");
        assert!(verify_phar(&phar).is_err());
        std::fs::write(&phar, "untrusted").unwrap();
        assert!(verify_phar(&phar).is_err());
        let fake = root.join("other.phar");
        std::fs::rename(&phar, &fake).unwrap();
        assert!(verify_phar(&fake).is_err());
        std::fs::remove_file(fake).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
