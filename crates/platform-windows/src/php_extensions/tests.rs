use super::*;
use std::{fs, path::PathBuf};

const PLAN: &str = "dea570f3-b5e3-4a68-abc2-04574906d33c";

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "menv-ext-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("ext")).unwrap();
        fs::write(root.join("php.exe"), b"fixture").unwrap();
        Self(root)
    }

    fn paths(&self) -> [PathBuf; 2] {
        files(&self.0.join("ext"), "php_redis.dll")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn publication_checks_both_files_and_restores_originals_on_failed_commit() {
    let root = Fixture::new();
    let paths = root.paths();
    let old = [b"old dll".as_slice(), b"old id"];
    let new = [b"new dll".as_slice(), b"new id"];
    replace_files(&paths, PLAN, None, Some(old), || Ok(())).unwrap();
    let proof = paths.each_ref().map(|p| file_proof(p, 64).unwrap());
    for update in [Some(new), None] {
        let err = replace_files(&paths, PLAN, Some(&proof), update, || {
            for (i, path) in paths.iter().enumerate() {
                assert_eq!(fs::read(path).ok().as_deref(), update.map(|n| n[i]));
            }
            Err(PortError::Platform("commit".into()))
        });
        assert_eq!(err, Err(PortError::Platform("commit".into())));
        assert_eq!(paths.each_ref().map(|p| file_proof(p, 64).unwrap()), proof);
    }
    replace_files(&paths, PLAN, Some(&proof), Some(new), || Ok(())).unwrap();
    let proof = paths.each_ref().map(|p| file_proof(p, 64).unwrap());
    replace_files(&paths, PLAN, Some(&proof), None, || Ok(())).unwrap();
    assert_eq!(fs::read_dir(root.0.join("ext")).unwrap().count(), 0);
}

#[test]
fn install_never_overwrites_an_unmanaged_dll_or_receipt() {
    for index in 0..2 {
        let root = Fixture::new();
        let paths = root.paths();
        fs::write(&paths[index], b"outside").unwrap();
        assert!(replace_files(&paths, PLAN, None, Some([b"dll", b"id"]), || panic!()).is_err());
        assert_eq!(fs::read(&paths[index]).unwrap(), b"outside");
        assert!(!paths[1 - index].exists());
    }
}

#[test]
fn stale_and_hard_linked_files_cannot_be_retired() {
    let root = Fixture::new();
    let paths = root.paths();
    replace_files(&paths, PLAN, None, Some([b"dll", b"id"]), || Ok(())).unwrap();
    let proof = paths.each_ref().map(|p| file_proof(p, 64).unwrap());
    fs::write(&paths[1], b"changed").unwrap();
    assert!(replace_files(&paths, PLAN, Some(&proof), None, || panic!()).is_err());
    assert_eq!(fs::read(&paths[0]).unwrap(), b"dll");
    assert_eq!(fs::read(&paths[1]).unwrap(), b"changed");
    fs::hard_link(&paths[0], root.0.join("outside")).unwrap();
    assert!(file_proof(&paths[0], 64).is_err());
}

#[test]
fn rollback_does_not_delete_modified_bytes_even_with_the_original_write_time() {
    let root = Fixture::new();
    let path = root.0.join("CORE_RL_MagickCore_.dll");
    let (lock, expected) = publication::publish(&path, PLAN, b"core").unwrap();
    let modified = lock.metadata().unwrap().modified().unwrap();
    drop(lock);
    fs::write(&path, b"drft").unwrap();
    fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert!(publication::remove_published(&path, &expected).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"drft");
}

#[test]
fn locked_dll_and_directory_cannot_be_replaced() {
    let root = Fixture::new();
    let paths = root.paths();
    replace_files(&paths, PLAN, None, Some([b"dll", b"id"]), || Ok(())).unwrap();
    let proof = paths.each_ref().map(|p| file_proof(p, 64).unwrap());
    let _dll = lock_extension_file(&paths[0]).unwrap();
    assert!(replace_files(&paths, PLAN, Some(&proof), None, || panic!()).is_err());
    assert_eq!(fs::read(&paths[0]).unwrap(), b"dll");
    drop(_dll);
    let _target = publication::lock_target(&root.0.join("php.exe")).unwrap();
    assert!(fs::rename(root.0.join("ext"), root.0.join("other")).is_err());
    assert_eq!(fs::read(&paths[1]).unwrap(), b"id");
}

#[test]
fn a_concurrent_install_during_rollback_is_preserved_with_the_retired_original() {
    let root = Fixture::new();
    let paths = root.paths();
    replace_files(&paths, PLAN, None, Some([b"dll", b"id"]), || Ok(())).unwrap();
    let proof = paths.each_ref().map(|p| file_proof(p, 64).unwrap());
    let failure = replace_files(&paths, PLAN, Some(&proof), None, || {
        fs::write(&paths[0], b"concurrent").unwrap();
        Err(changed())
    })
    .unwrap_err();
    assert!(failure.to_string().contains("恢复"));
    assert_eq!(fs::read(&paths[0]).unwrap(), b"concurrent");
    assert_eq!(
        fs::read(sibling(&paths[0], PLAN, "retired")).unwrap(),
        b"dll"
    );
}

#[test]
fn ownership_requires_both_the_exact_catalog_record_and_matching_dll_contents() {
    let root = Fixture::new();
    let paths = root.paths();
    let mut artifact = list_php_extensions()
        .unwrap()
        .into_iter()
        .find(|a| a.name == "redis")
        .unwrap();
    artifact.dll_size_bytes = 3;
    artifact.dll_sha256 = ini_hash(b"dll");
    let catalog = [artifact];
    fs::write(&paths[0], b"dll").unwrap();
    assert!(inspect_local(&paths, &catalog).is_err());
    fs::write(&paths[1], "unknown").unwrap();
    assert!(inspect_local(&paths, &catalog).is_err());
    fs::write(&paths[1], &catalog[0].artifact_id).unwrap();
    assert!(inspect_local(&paths, &catalog).unwrap().is_some());
    fs::write(&paths[0], b"bad").unwrap();
    assert!(inspect_local(&paths, &catalog).is_err());
}

fn imagick() -> Artifact {
    let mut artifact = list_php_extensions().unwrap().remove(0);
    artifact.name = "imagick".into();
    artifact.artifact_id = "fixture-imagick".into();
    artifact.dll_name = "php_imagick.dll".into();
    artifact.dll_size_bytes = 3;
    artifact.dll_sha256 = ini_hash(b"dll");
    artifact.runtime_files = [
        "CORE_RL_MagickCore_.dll",
        "CORE_RL_MagickWand_.dll",
        "IM_MOD_RL_png_.dll",
    ]
    .map(|name| crate::php_extension_catalog::RuntimeFile {
        name: name.into(),
        size_bytes: 4,
        sha256: ini_hash(b"core"),
    })
    .into();
    artifact
}

fn imagick_bytes(artifact: &Artifact) -> Vec<(String, Vec<u8>)> {
    vec![
        (artifact.dll_name.clone(), b"dll".to_vec()),
        (artifact.runtime_files[0].name.clone(), b"core".to_vec()),
        (artifact.runtime_files[1].name.clone(), b"core".to_vec()),
        (artifact.runtime_files[2].name.clone(), b"core".to_vec()),
    ]
}

#[test]
fn imagick_requires_the_complete_private_directory_and_no_public_collision() {
    let root = Fixture::new();
    let ext = root.0.join("ext");
    let catalog = [imagick()];
    let artifact = &catalog[0];
    let paths = files(&ext, &artifact.dll_name);
    let private = ext.join("menv-imagick");
    assert_eq!(paths[0], private.join("php_imagick.dll"));
    assert!(inspect_local(&paths, &catalog).unwrap().is_none());
    fs::create_dir(&private).unwrap();
    assert!(inspect_local(&paths, &catalog).is_err());
    fs::write(&paths[0], b"dll").unwrap();
    fs::write(&paths[1], &artifact.artifact_id).unwrap();
    assert!(inspect_local(&paths, &catalog).is_err());
    let core = root.0.join(&artifact.runtime_files[0].name);
    fs::write(root.0.join(&artifact.runtime_files[1].name), b"core").unwrap();
    fs::write(private.join(&artifact.runtime_files[2].name), b"core").unwrap();
    fs::write(&core, b"drft").unwrap();
    assert!(inspect_local(&paths, &catalog).is_err());
    fs::write(&core, b"core").unwrap();
    assert!(inspect_local(&paths, &catalog).unwrap().is_some());
    for conflict in [
        ext.join("PHP_IMAGICK.DLL"),
        ext.join(".php_imagick.dll.menv"),
        private.join("extra.dll"),
        private.join(&artifact.runtime_files[0].name),
        root.0.join("core_rl_unknown_.DLL"),
    ] {
        fs::write(&conflict, b"external").unwrap();
        assert!(inspect_local(&paths, &catalog).is_err());
        fs::remove_file(&conflict).unwrap();
    }
    fs::hard_link(&core, root.0.join("external")).unwrap();
    assert!(inspect_local(&paths, &catalog).is_err());
}

#[test]
fn imagick_publication_rolls_back_the_whole_bundle_and_holds_the_dependencies() {
    let root = Fixture::new();
    let ext = root.0.join("ext");
    let catalog = [imagick()];
    let artifact = &catalog[0];
    let paths = files(&ext, &artifact.dll_name);
    let private = ext.join("menv-imagick");
    let core = root.0.join(&artifact.runtime_files[0].name);
    let bytes = imagick_bytes(artifact);
    let result = replace_extension(
        &paths,
        PLAN,
        artifact,
        None,
        Some(&bytes),
        || Err(changed()),
    );
    assert_eq!(result, Err(changed()));
    assert_eq!(fs::read_dir(&ext).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
    replace_extension(&paths, PLAN, artifact, None, Some(&bytes), || Ok(())).unwrap();
    let original = inspect_local(&paths, &catalog).unwrap().unwrap();
    assert!(!private.join(&artifact.runtime_files[0].name).exists());
    assert!(private.join(&artifact.runtime_files[2].name).is_file());
    let dependency = lock_extension_file(&core).unwrap();
    assert!(replace_extension(&paths, PLAN, artifact, Some(&original), None, || panic!()).is_err());
    drop(dependency);
    assert_eq!(fs::read(&core).unwrap(), b"core");
    for next in [Some(bytes.as_slice()), None] {
        let result = replace_extension(&paths, PLAN, artifact, Some(&original), next, || {
            if next.is_some() {
                assert!(fs::write(&core, b"drft").is_err());
                assert!(fs::rename(&private, ext.join("outside")).is_err());
            } else {
                assert!(!private.exists());
                assert!(!core.exists());
            }
            Err(changed())
        });
        assert_eq!(result, Err(changed()));
        assert_eq!(fs::read(&core).unwrap(), b"core");
        assert_eq!(fs::read_dir(&ext).unwrap().count(), 1);
    }
    replace_extension(
        &paths,
        PLAN,
        artifact,
        Some(&original),
        Some(&bytes),
        || Ok(()),
    )
    .unwrap();
    let updated = inspect_local(&paths, &catalog).unwrap().unwrap();
    replace_extension(&paths, PLAN, artifact, Some(&updated), None, || Ok(())).unwrap();
    assert_eq!(fs::read_dir(&ext).unwrap().count(), 0);
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
}

#[test]
fn imagick_preserves_root_conflicts_and_rolls_back_partial_publication() {
    let root = Fixture::new();
    let ext = root.0.join("ext");
    let artifact = imagick();
    let paths = files(&ext, &artifact.dll_name);
    let bytes = imagick_bytes(&artifact);
    let second = root.0.join(&artifact.runtime_files[1].name);
    for conflict in [second.clone(), sibling(&second, PLAN, "incoming")] {
        fs::write(&conflict, b"outside").unwrap();
        if conflict == second {
            assert!(inspect_local(&paths, std::slice::from_ref(&artifact)).is_err());
        }
        assert!(
            replace_extension(&paths, PLAN, &artifact, None, Some(&bytes), || panic!()).is_err()
        );
        assert_eq!(fs::read(&conflict).unwrap(), b"outside");
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 3);
        assert_eq!(fs::read_dir(&ext).unwrap().count(), 0);
        fs::remove_file(conflict).unwrap();
    }
}

#[test]
fn imagick_rollback_never_removes_unexpected_private_files() {
    let root = Fixture::new();
    let ext = root.0.join("ext");
    let artifact = imagick();
    let paths = files(&ext, &artifact.dll_name);
    let private = ext.join(IMAGICK_DIR);
    let foreign = private.join("foreign.txt");
    let bytes = imagick_bytes(&artifact);
    let error = replace_extension(&paths, PLAN, &artifact, None, Some(&bytes), || {
        fs::write(&foreign, b"external").unwrap();
        Err(changed())
    })
    .unwrap_err();
    assert!(error.to_string().contains("恢复"));
    assert_eq!(fs::read(&foreign).unwrap(), b"external");
    assert_eq!(fs::read_dir(&private).unwrap().count(), 1);
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 2);
}

#[test]
fn imagick_catalog_layout_keeps_all_27_core_libraries_next_to_php_only() {
    let mut builds: Vec<_> = list_php_extensions()
        .unwrap()
        .into_iter()
        .filter(|a| a.name == "imagick")
        .collect();
    assert_eq!(builds.len(), 6);
    for build in &builds {
        assert_eq!(build.runtime_files.len(), 169);
        assert_eq!(imagick_root_count(build), 27);
    }
    let root = Fixture::new();
    let ext = root.0.join("ext");
    let private = ext.join(IMAGICK_DIR);
    let artifact = &mut builds[0];
    let paths = files(&ext, &artifact.dll_name);
    let mut bytes = vec![(artifact.dll_name.clone(), b"dll".to_vec())];
    artifact.dll_size_bytes = 3;
    artifact.dll_sha256 = ini_hash(b"dll");
    for file in &mut artifact.runtime_files {
        file.size_bytes = file.name.len() as u64;
        file.sha256 = ini_hash(file.name.as_bytes());
        bytes.push((file.name.clone(), file.name.as_bytes().to_vec()));
    }
    let artifact = &builds[0];
    fs::write(root.0.join("outside.dll"), b"unrelated").unwrap();
    let _target = publication::lock_target(&root.0.join("php.exe")).unwrap();
    replace_extension(&paths, PLAN, artifact, None, Some(&bytes), || {
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 27 + 3);
        assert_eq!(fs::read_dir(&private).unwrap().count(), 169 - 27 + 2);
        assert!(private.join("LICENSE.ImageMagick").is_file());
        assert!(root.0.join("CORE_RL_MagickCore_.dll").is_file());
        assert!(inspect_local(&paths, &builds)?.is_some());
        Ok(())
    })
    .unwrap();
    let original = inspect_local(&paths, &builds).unwrap().unwrap();
    let locks = lock_artifact(&ext, artifact).unwrap();
    assert_eq!(locks.len(), 27 + 143 + 2);
    for path in [
        root.0.join("CORE_RL_MagickWand_.dll"),
        private.join("LICENSE"),
        paths[0].clone(),
        paths[1].clone(),
    ] {
        assert!(fs::write(path, b"blocked").is_err());
    }
    drop(locks);
    let conflict = sibling(&root.0.join("CORE_RL_MagickWand_.dll"), PLAN, "retired");
    fs::write(&conflict, b"external").unwrap();
    assert!(replace_extension(&paths, PLAN, artifact, Some(&original), None, || panic!()).is_err());
    assert_eq!(fs::read(&conflict).unwrap(), b"external");
    fs::remove_file(conflict).unwrap();
    replace_extension(&paths, PLAN, artifact, Some(&original), None, || Ok(())).unwrap();
    assert_eq!(fs::read_dir(&root.0).unwrap().count(), 3);
    assert_eq!(fs::read(root.0.join("outside.dll")).unwrap(), b"unrelated");
    assert_eq!(fs::read_dir(&ext).unwrap().count(), 0);
}

#[test]
fn imagick_never_retires_a_replaced_dependency_or_overwrites_a_concurrent_install() {
    let root = Fixture::new();
    let ext = root.0.join("ext");
    let catalog = [imagick()];
    let artifact = &catalog[0];
    let paths = files(&ext, &artifact.dll_name);
    let private = ext.join("menv-imagick");
    let core = root.0.join(&artifact.runtime_files[0].name);
    let bytes = imagick_bytes(artifact);
    replace_extension(&paths, PLAN, artifact, None, Some(&bytes), || Ok(())).unwrap();
    let original = inspect_local(&paths, &catalog).unwrap().unwrap();
    fs::rename(&core, root.0.join("old")).unwrap();
    fs::write(&core, b"core").unwrap();
    assert!(replace_extension(&paths, PLAN, artifact, Some(&original), None, || panic!()).is_err());
    let current = inspect_local(&paths, &catalog).unwrap().unwrap();
    let error = replace_extension(&paths, PLAN, artifact, Some(&current), None, || {
        fs::write(&core, b"outside").unwrap();
        Err(changed())
    })
    .unwrap_err();
    assert!(error.to_string().contains("恢复"));
    assert_eq!(fs::read(&core).unwrap(), b"outside");
    assert!(!private.exists());
    assert!(sibling(&private, PLAN, "retired")
        .join("php_imagick.dll")
        .is_file());
    assert_eq!(fs::read(sibling(&core, PLAN, "retired")).unwrap(), b"core");
}

#[test]
fn enabled_directives_are_distinguished_from_comments_and_similar_names() {
    let imagick = r#"extension="${MENV_IMAGICK_DIR}\php_imagick.dll""#;
    assert!(references(imagick, "imagick"));
    assert!(!references(imagick, "redis"));
    assert!(references(r"extension=${UNKNOWN}\php_imagick.dll", "redis"));
    assert!(references(
        r"extension=${MENV_IMAGICK_DIR}\other.dll",
        "redis"
    ));
    for text in [
        "extension=Redis",
        " zend_extension = 'PHP_REDIS.DLL' ;ok",
        r#"extension="D:\PHP\ext\php_redis.dll""#,
        "extension=${REDIS_DLL}",
    ] {
        assert!(references(text, "redis"));
    }
    assert!(!references(
        ";extension=redis\nextension=rediscluster\n#extension=redis",
        "redis"
    ));
}

fn runtime(root: &Fixture) -> RuntimeRecord {
    let exe = local_path(&root.0.join("php.exe")).unwrap();
    let mut runtime = RuntimeRecord::discovered(
        RuntimeId::windows_php(&exe).unwrap(),
        RuntimeFamily::Php,
        "8.3.38",
        Architecture::X64,
        exe,
        cxszn_menv_domain::RuntimeSource::Manual,
    );
    runtime.thread_safety = PhpThreadSafety::Nts;
    runtime
}

#[test]
fn uninstall_checks_version_and_saved_website_ini_without_loading_them() {
    let root = Fixture::new();
    let runtime = runtime(&root);
    let path = root.0.join("custom.ini");
    let site = PhpSite {
        id: "test".into(),
        name: "shop".into(),
        runtime_id: runtime.id.clone(),
        executable_path: runtime.executable_path.clone(),
        version: "8.3.38".into(),
        docroot: "unused".into(),
        port: 8888,
        created_at: String::new(),
        updated_at: String::new(),
        binding_removed: false,
        project: Some(cxszn_menv_domain::PhpSiteProject {
            project_root: "unused".into(),
            run_directory: "public".into(),
            framework: "php".into(),
            server_mode: "php".into(),
            ini_mode: "custom".into(),
            ini_path: Some(local_path(&path).unwrap()),
        }),
    };
    fs::write(&path, "extension=redis").unwrap();
    assert!(check_unused(&root.0, &runtime, std::slice::from_ref(&site), "redis").is_err());
    fs::write(&path, ";extension=php_redis.dll").unwrap();
    assert!(check_unused(&root.0, &runtime, &[site], "redis").is_ok());
    fs::write(root.0.join("php.ini"), "extension=redis").unwrap();
    assert!(check_unused(&root.0, &runtime, &[], "redis").is_err());
}

#[test]
fn mismatched_abi_flavor_zend_and_architecture_reject_signed_artifacts() {
    let catalog = list_php_extensions().unwrap();
    let xdebug = catalog
        .iter()
        .find(|a| a.name == "xdebug" && a.matches("8.3", "nts", "x64", "vs16"))
        .unwrap();
    let mut build = ExtensionProbe {
        version: "8.3.38".into(),
        thread_safety: PhpThreadSafety::Nts,
        architecture: Architecture::X64,
        compiler: "Visual C++ 2019".into(),
        extension_build: "API20230831,NTS,VS16".into(),
        zend_extension_build: "API420230831,NTS,VS16".into(),
        modules: Default::default(),
        had_startup_diagnostics: false,
    };
    assert!(compatible(&build, xdebug));
    let root = Fixture::new();
    fs::write(root.0.join(r"ext\PHP_REDIS.DLL"), b"outside").unwrap();
    let rows = extension_options(&runtime(&root), &build).unwrap();
    assert!(rows.iter().any(|r| r.file_name == "php_imagick.dll"
        && r.artifact_id.as_deref() == Some("php_imagick-3.8.1-8.3-nts-vs16-x64")));
    fs::write(root.0.join(r"ext\PHP_IMAGICK.DLL"), b"external").unwrap();
    assert!(verified_imagick_directory(&root.0.join("php.exe"))
        .unwrap()
        .is_none());
    assert!(extension_options(&runtime(&root), &build)
        .unwrap()
        .iter()
        .any(|r| r.name == "imagick" && r.artifact_id.is_none() && r.reason.is_some()));
    fs::create_dir(root.0.join(r"ext\menv-imagick")).unwrap();
    assert!(verified_imagick_directory(&root.0.join("php.exe")).is_err());
    assert!(rows
        .iter()
        .any(|r| r.name == "redis" && r.artifact_id.is_none() && r.reason.is_some()));
    assert!(rows
        .iter()
        .any(|r| r.name == "xdebug" && r.artifact_id.is_some()));
    assert!(rows
        .iter()
        .any(|r| r.name == "mongodb" && r.artifact_id.is_none()));
    build.modules.insert("apcu".into(), "5.1.27".into());
    let rows = extension_options(&runtime(&root), &build).unwrap();
    assert!(rows
        .iter()
        .any(|r| r.name == "apcu" && r.artifact_id.is_none() && r.reason.is_some()));
    let mut detected = runtime(&root);
    detected.availability = Availability::DetectedUnmanaged;
    detected.ownership = Ownership::DetectedUnmanaged;
    assert!(extension_options(&detected, &build)
        .unwrap()
        .iter()
        .all(|r| r.artifact_id.is_none() && !r.can_upgrade));
    build.architecture = Architecture::X86;
    assert!(!compatible(&build, xdebug));
    build.architecture = Architecture::X64;
    build.thread_safety = PhpThreadSafety::Ts;
    assert!(!compatible(&build, xdebug));
    build.thread_safety = PhpThreadSafety::Nts;
    build.zend_extension_build.clear();
    assert!(!compatible(&build, xdebug));
    build.zend_extension_build = "API420230831,NTS,VS16".into();
    build.extension_build = "API20230831,NTS,VS17".into();
    assert!(!compatible(&build, xdebug));
}
