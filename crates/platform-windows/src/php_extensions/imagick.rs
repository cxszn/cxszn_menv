use super::*;
use crate::php_ini::rename_ini_file;
use publication::{
    delete, lock_dir, proof, publish, read_lock, recovery, remove_published, writable,
};
use std::{collections::HashSet, fs::File};

const RECEIPT: &str = ".php_imagick.dll.menv";

pub(super) fn core(name: &str) -> bool {
    name.starts_with("CORE_RL_") && name.ends_with(".dll")
}

fn php_root(directory: &Path) -> Result<&Path, PortError> {
    directory
        .parent()
        .and_then(Path::parent)
        .ok_or_else(changed)
}

fn core_paths(directory: &Path) -> Result<HashSet<PathBuf>, PortError> {
    let mut paths = HashSet::new();
    for item in fs::read_dir(php_root(directory)?).map_err(failed)? {
        let item = item.map_err(failed)?;
        let name = item.file_name().to_string_lossy().to_ascii_lowercase();
        if name.starts_with("core_rl_") && name.ends_with(".dll") {
            paths.insert(item.path());
        }
    }
    Ok(paths)
}

pub(super) fn present(directory: &Path) -> Result<bool, PortError> {
    let ext = directory.parent().ok_or_else(changed)?;
    let present = exists(directory)?;
    if !present && !core_paths(directory)?.is_empty() {
        return Err(failed("PHP 目录已有外部 ImageMagick 运行库，已保留原件。"));
    }
    if !exists(ext)? {
        return Ok(false);
    }
    let mut matches = 0;
    for item in fs::read_dir(ext).map_err(failed)? {
        let name = item.map_err(failed)?.file_name();
        if name.eq_ignore_ascii_case(IMAGICK_DLL) || name.eq_ignore_ascii_case(RECEIPT) {
            return Err(failed("ext 中已有外部 Imagick 文件，已保留原件。"));
        }
        matches += usize::from(name.eq_ignore_ascii_case(IMAGICK_DIR));
    }
    if matches != usize::from(present) || (present && !directory.is_dir()) {
        return Err(changed());
    }
    Ok(present)
}

fn identity<'a>(directory: &Path, ids: impl Iterator<Item = &'a str>) -> Result<String, PortError> {
    let (_, mut snapshot) = open_entry(directory, Access::Inspect)?;
    for id in ids {
        snapshot.push('|');
        snapshot.push_str(id);
    }
    Ok(ini_hash(snapshot.as_bytes()))
}

// The signed artifact ID in the receipt binds every member, including the two licenses.
pub(super) fn verify(
    directory: &Path,
    artifact: &Artifact,
    exclusive: bool,
) -> Result<(Vec<(PathBuf, File)>, String), PortError> {
    let mut paths = core_paths(directory)?;
    for item in fs::read_dir(directory).map_err(failed)? {
        paths.insert(item.map_err(failed)?.path());
        if paths.len() > artifact.runtime_files.len() + 2 {
            return Err(changed());
        }
    }
    let receipt = artifact.artifact_id.as_bytes();
    let receipt_hash = ini_hash(receipt);
    let main = (IMAGICK_DLL, artifact.dll_size_bytes, &artifact.dll_sha256);
    let record = (RECEIPT, receipt.len() as u64, &receipt_hash);
    let runtime = artifact
        .runtime_files
        .iter()
        .map(|f| (f.name.as_str(), f.size_bytes, &f.sha256));
    let mut ids = Vec::with_capacity(paths.len());
    let mut locks = Vec::with_capacity(paths.len());
    let private = runtime.clone().filter(|(name, _, _)| !core(name));
    let libraries = runtime.filter(|(name, _, _)| core(name));
    for (name, size, digest) in [main]
        .into_iter()
        .chain(private)
        .chain([record])
        .chain(libraries)
    {
        let parent = if core(name) {
            php_root(directory)?
        } else {
            directory
        };
        let path = parent.join(name);
        if !paths.remove(&path) {
            return Err(changed());
        }
        let file = if exclusive {
            writable(&path, false)?
        } else {
            read_lock(&path)?
        };
        let actual = proof(&path, &file, size)?;
        if actual.size != size || actual.sha256 != *digest {
            return Err(changed());
        }
        ids.push(actual.id);
        locks.push((path, file));
    }
    Ok((locks, identity(directory, ids.iter().map(String::as_str))?))
}

struct Staged {
    directory: PathBuf,
    handle: File,
    created: Vec<(String, FileProof)>,
}

impl Staged {
    fn remove(self) -> Result<(), PortError> {
        for (name, expected) in self.created {
            remove_published(&self.directory.join(name), &expected)?;
        }
        delete(&self.handle)
    }
}

pub(super) fn replace(
    directory: &Path,
    plan: &str,
    artifact: &Artifact,
    previous: Option<&Owned<'_>>,
    next: Option<&[(String, Vec<u8>)]>,
    verify_and_commit: impl FnOnce() -> Result<(), PortError>,
) -> Result<(), PortError> {
    if present(directory)? != previous.is_some() {
        return Err(changed());
    }
    let incoming = sibling(directory, plan, "incoming");
    let retired = sibling(directory, plan, "retired");
    let mut staged = None;
    let mut original = None;
    let mut retired_files = Vec::new();
    let mut retired_libraries = Vec::new();
    let mut created_libraries = Vec::new();
    let root = php_root(directory)?;
    let result = (|| {
        if let Some(bytes) = next {
            fs::create_dir(&incoming).map_err(failed)?;
            let stage = staged.insert(Staged {
                handle: lock_dir(&incoming, true).map_err(|_| recovery(&incoming))?,
                directory: incoming,
                created: Vec::new(),
            });
            let members = bytes
                .iter()
                .filter(|(name, _)| !core(name))
                .map(|(name, bytes)| (name.as_str(), bytes.as_slice()));
            for (name, bytes) in members.chain([(RECEIPT, artifact.artifact_id.as_bytes())]) {
                let (_, expected) = publish(&stage.directory.join(name), plan, bytes)?;
                stage.created.push((name.to_owned(), expected));
            }
        }
        if let Some(old) = previous {
            let Proof::Imagick(expected) = &old.proof else {
                return Err(changed());
            };
            let handle = lock_dir(directory, true)?;
            if verify(directory, old.artifact, true)?.1 != *expected {
                return Err(changed());
            }
            // NTFS requires the child handles closed while renaming a directory.
            rename_ini_file(&handle, &retired).map_err(|_| changed())?;
            original = Some(handle);
            let (files, identity) = verify(&retired, old.artifact, true)?;
            if identity != *expected {
                return Err(changed());
            }
            for (path, file) in files {
                if path.parent() == Some(root) {
                    rename_ini_file(&file, &sibling(&path, plan, "retired"))
                        .map_err(|_| changed())?;
                    retired_libraries.push((path, file));
                } else {
                    retired_files.push(file);
                }
            }
        }
        let _locks;
        if let (Some(stage), Some(bytes)) = (&mut staged, next) {
            for (name, bytes) in bytes.iter().filter(|(name, _)| core(name)) {
                let path = root.join(name);
                let (lock, expected) = publish(&path, plan, bytes)?;
                created_libraries.push((path, lock, expected));
            }
            let expected = identity(
                &stage.directory,
                stage
                    .created
                    .iter()
                    .map(|(_, file)| file.id.as_str())
                    .chain(
                        created_libraries
                            .iter()
                            .map(|(_, _, file)| file.id.as_str()),
                    ),
            )?;
            rename_ini_file(&stage.handle, directory).map_err(|_| changed())?;
            stage.directory = directory.to_owned();
            let (files, actual) = verify(directory, artifact, false)?;
            if actual != expected {
                return Err(changed());
            }
            _locks = files;
        }
        if present(directory)? != next.is_some() {
            return Err(changed());
        }
        verify_and_commit()
    })();
    if result.is_err() {
        drop(retired_files);
        let mut incomplete = false;
        if let Some(stage) = staged {
            incomplete |= stage.remove().is_err();
        }
        for (path, lock, expected) in created_libraries {
            drop(lock);
            incomplete |= remove_published(&path, &expected).is_err();
        }
        for (path, file) in retired_libraries {
            incomplete |= rename_ini_file(&file, &path).is_err();
        }
        if incomplete {
            return Err(recovery(root));
        }
        if let Some(handle) = original {
            rename_ini_file(&handle, directory).map_err(|_| recovery(&retired))?;
        }
    } else if let Some(handle) = original {
        for file in retired_files
            .into_iter()
            .chain(retired_libraries.into_iter().map(|(_, file)| file))
        {
            delete(&file).map_err(|_| recovery(&retired))?;
        }
        delete(&handle).map_err(|_| recovery(&retired))?;
    }
    result
}
