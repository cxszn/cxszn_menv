use super::*;
use crate::php_ini::rename_ini_file;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};
use windows::Win32::{
    Foundation::HANDLE,
    Storage::FileSystem::{
        FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    },
};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FileProof {
    pub id: String,
    pub sha256: String,
    pub size: u64,
}

pub(super) fn proof(path: &Path, file: &File, limit: u64) -> Result<FileProof, PortError> {
    let (_, id) = open_entry(path, Access::Manual)?;
    if !id.starts_with('f') || file.metadata().map_err(failed)?.len() > limit {
        return Err(changed());
    }
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(failed)?;
    if bytes.len() as u64 > limit {
        return Err(changed());
    }
    Ok(FileProof {
        id,
        sha256: ini_hash(&bytes),
        size: bytes.len() as u64,
    })
}

pub(crate) fn read_lock(path: &Path) -> Result<File, PortError> {
    local_path(path)?;
    ensure_no_reparse(path, false)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(failed)?;
    let metadata = file.metadata().map_err(failed)?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(changed());
    }
    Ok(file)
}

pub(super) fn lock_dir(path: &Path, movable: bool) -> Result<File, PortError> {
    ensure_no_reparse(path, false)?;
    let access = if movable {
        FILE_GENERIC_READ | DELETE
    } else {
        FILE_GENERIC_READ
    };
    let dir = OpenOptions::new()
        .read(true)
        .access_mode(access.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .map_err(failed)?;
    let metadata = dir.metadata().map_err(failed)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return Err(changed());
    }
    Ok(dir)
}

pub(super) fn lock_target(exe: &Path) -> Result<[File; 3], PortError> {
    Ok([
        lock_dir(exe.parent().ok_or_else(changed)?, false)?,
        lock_dir(&exe.with_file_name("ext"), false)?,
        read_lock(exe)?,
    ])
}

pub(super) fn file_proof(path: &Path, limit: u64) -> Result<FileProof, PortError> {
    proof(path, &read_lock(path)?, limit)
}

pub(super) fn delete(file: &File) -> Result<(), PortError> {
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    }
    .map_err(failed)
}

pub(super) fn recovery(directory: &Path) -> PortError {
    failed(format!(
        "扩展文件未能完整恢复或清理，请检查保留的文件。{}",
        directory.display()
    ))
}

pub(super) fn writable(path: &Path, create: bool) -> Result<File, PortError> {
    ensure_no_reparse(path, create)?;
    OpenOptions::new()
        .write(true)
        .access_mode((FILE_GENERIC_READ | FILE_GENERIC_WRITE | DELETE).0)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .create_new(create)
        .open(path)
        .map_err(|error| failed(format!("请检查扩展文件占用、写入权限和目标冲突。{error}")))
}

// Windows loaders need the writable handle closed. Recheck the same file ID
// and bytes under a read lock before the isolated probe and state commit.
pub(super) fn publish(
    path: &Path,
    plan: &str,
    bytes: &[u8],
) -> Result<(File, FileProof), PortError> {
    let temp = sibling(path, plan, "incoming");
    let mut file = writable(&temp, true)?;
    let staged = (|| {
        file.write_all(bytes)
            .and_then(|_| file.sync_all())
            .and_then(|_| file.rewind())
            .map_err(failed)?;
        let staged = proof(&temp, &file, bytes.len() as u64)?;
        if staged.sha256 != ini_hash(bytes) {
            return Err(changed());
        }
        rename_ini_file(&file, path).map_err(|_| changed())?;
        Ok(staged)
    })();
    let staged = staged.map_err(|error| {
        if delete(&file).is_err() {
            recovery(&temp)
        } else {
            error
        }
    })?;
    drop(file);
    let verify = || {
        let lock = read_lock(path)?;
        let actual = proof(path, &lock, staged.size)?;
        // Windows records the new last-write time when closing the writer.
        if actual.id.rsplitn(3, '.').last() != staged.id.rsplitn(3, '.').last()
            || actual.sha256 != staged.sha256
        {
            return Err(changed());
        }
        Ok((lock, actual))
    };
    verify().map_err(|_: PortError| recovery(path))
}

pub(super) fn remove_published(path: &Path, expected: &FileProof) -> Result<(), PortError> {
    let file = writable(path, false)?;
    if proof(path, &file, expected.size)? != *expected {
        return Err(changed());
    }
    delete(&file)
}

pub(super) fn replace_files(
    paths: &[PathBuf; 2],
    plan: &str,
    previous: Option<&[FileProof; 2]>,
    next: Option<[&[u8]; 2]>,
    verify_and_commit: impl FnOnce() -> Result<(), PortError>,
) -> Result<(), PortError> {
    let mut retired = Vec::new();
    let mut created = Vec::new();
    let result = (|| {
        if let Some(previous) = previous {
            for (path, expected) in paths.iter().zip(previous) {
                let file = writable(path, false)?;
                if proof(path, &file, expected.size)? != *expected {
                    return Err(changed());
                }
                rename_ini_file(&file, &sibling(path, plan, "retired")).map_err(|_| changed())?;
                retired.push((path, file));
            }
        }
        if let Some(next) = next {
            for (path, bytes) in paths.iter().zip(next) {
                let (lock, expected) = publish(path, plan, bytes)?;
                created.push((path, lock, expected));
            }
        }
        verify_and_commit()
    })();
    let mut incomplete = false;
    if result.is_err() {
        for (path, lock, expected) in created.into_iter().rev() {
            drop(lock);
            incomplete |= remove_published(path, &expected).is_err();
        }
        for (path, file) in retired {
            incomplete |= rename_ini_file(&file, path).is_err();
        }
    } else {
        for (_, file) in retired {
            incomplete |= delete(&file).is_err();
        }
    }
    if incomplete {
        return Err(recovery(paths[0].parent().unwrap()));
    }
    result
}
