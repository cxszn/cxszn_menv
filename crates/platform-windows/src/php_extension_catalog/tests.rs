use super::*;
use std::io::Write;
use zip::{write::SimpleFileOptions, ZipWriter};

#[test]
fn lists_only_matching_signed_builds_newest_first() {
    let list = list_php_extensions().unwrap();
    for (php, compiler) in [("8.3.38", "VS16"), ("8.4.29", "vs17"), ("8.5.14", "VS17")] {
        for flavor in ["nts", "ts"] {
            let builds: Vec<_> = list
                .iter()
                .filter(|a| a.matches(php, flavor, "x64", compiler))
                .collect();
            for name in [
                "redis", "igbinary", "apcu", "mongodb", "xdebug", "yaml", "imagick",
            ] {
                assert!(builds
                    .iter()
                    .any(|a| a.name == name && a.zend_extension == (name == "xdebug")));
            }
            let versions: Vec<_> = builds
                .iter()
                .filter(|a| a.name == "apcu")
                .map(|a| &a.version)
                .collect();
            assert!(
                versions.len() >= 2 && compare_extension_versions(versions[0], versions[1]).is_gt()
            );
        }
    }
    let redis = list
        .iter()
        .find(|a| a.name == "redis" && a.matches("8.5", "NTS", "x86_64", "vs17"))
        .unwrap();
    assert!(!redis.matches("8.5", "ts", "x64", "vs17"));
    assert!(!redis.matches("8.5", "nts", "x86", "vs17"));
    assert!(!redis.matches("8.5", "nts", "x64", "vs16"));
    assert!(!redis.matches("8.4", "nts", "x64", "vs17"));
    assert!(!redis.matches("8.5.invalid", "nts", "x64", "vs17"));
    assert!(compare_extension_versions("5.1.10", "5.1.9").is_gt());
}

#[test]
fn installed_runtime_still_requires_the_signed_contents_after_catalog_expiry() {
    let mut raw: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    let expired = time::OffsetDateTime::from_unix_timestamp(1_893_456_000).unwrap();
    assert!(parse_for(CATALOG, CatalogUse::NewOperation(expired)).is_err());
    let installed = parse_for(CATALOG, CatalogUse::InstalledFiles).unwrap();
    assert!(installed.iter().any(|a| a.name == "imagick"));
    raw["artifacts"][0]["dll_sha256"] = "a".repeat(64).into();
    assert!(parse_for(&raw.to_string(), CatalogUse::InstalledFiles).is_err());
}

#[test]
fn rejects_changed_metadata_expired_or_revoked_artifacts() {
    let mut raw: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    raw["artifacts"][0]["dll_sha256"] = "a".repeat(64).into();
    assert!(parse_catalog(&raw.to_string()).is_err());
    let mut raw: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    raw["expires_at"] = "2026-12-20T00:00:01.000Z".into();
    assert!(parse_catalog(&raw.to_string())
        .unwrap_err()
        .to_string()
        .contains("validity window"));
    let mut raw: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    raw["signature"]["key_id"] = "unknown".into();
    assert!(parse_catalog(&raw.to_string())
        .unwrap_err()
        .to_string()
        .contains("not trusted"));
    let mut raw: serde_json::Value = serde_json::from_str(CATALOG).unwrap();
    raw["policy"]["min_app_version"] = "999.0.0".into();
    assert!(parse_catalog(&raw.to_string())
        .unwrap_err()
        .to_string()
        .contains("newer application"));
    let mut doc: ExtensionCatalog = serde_json::from_str(CATALOG).unwrap();
    let id = doc.artifacts[0].artifact_id.clone();
    doc.policy.revoked_artifact_ids.push(id.clone());
    assert!(doc.available().unwrap().iter().all(|a| a.artifact_id != id));
    let mut doc: ExtensionCatalog = serde_json::from_str(CATALOG).unwrap();
    let name = doc.artifacts[0].name.clone();
    doc.policy
        .min_versions
        .insert(name.clone(), "999.0.0".into());
    assert!(doc.available().unwrap().iter().all(|a| a.name != name));
    let mut changed = list_php_extensions().unwrap().remove(0);
    let original = changed.clone();
    changed.url.push_str("?redirect=1");
    assert!(!changed.valid());
    assert!(download_php_extension(&changed).is_err());
    let mut changed = original;
    changed.extension_build = "API20250925,NTS,VS16".into();
    assert!(!changed.valid());
}

fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn test_dll(artifact: &mut PhpExtensionArtifact) -> Vec<u8> {
    let mut dll = vec![0; 128];
    dll[..2].copy_from_slice(b"MZ");
    dll[60] = 64;
    dll[64..70].copy_from_slice(b"PE\0\0\x64\x86");
    dll[87] = 0x20;
    dll[88..90].copy_from_slice(&0x20bu16.to_le_bytes());
    dll.extend_from_slice(artifact.extension_build.as_bytes());
    dll.push(0);
    artifact.dll_size_bytes = dll.len() as u64;
    artifact.dll_sha256 = digest(&dll);
    dll
}

#[test]
fn rejects_unsafe_zip_and_mismatched_dll_even_if_zip_digest_matches() {
    let mut artifact = list_php_extensions()
        .unwrap()
        .into_iter()
        .find(|a| a.matches("8.5", "nts", "x64", "vs17") && a.name == "redis")
        .unwrap();
    let mut dll = test_dll(&mut artifact);
    for extra in [
        "README",
        "../escape",
        "lib/../../bad",
        "C:/bad",
        "php_other.dll",
        "libzstd.dll",
        "PHP_REDIS.DLL",
        "file:stream",
    ] {
        let zip = archive(&[("php_redis.dll", &dll), (extra, b"unused")]);
        artifact.size_bytes = zip.len() as u64;
        artifact.sha256 = digest(&zip);
        assert_eq!(
            verified_dll(&artifact, &zip).is_ok(),
            extra == "README",
            "{extra}"
        );
    }
    let zip = archive(&[("php_redis.dll", &dll)]);
    artifact.size_bytes = zip.len() as u64;
    assert!(verified_dll(&artifact, &zip).is_err());
    artifact.sha256 = digest(&zip);
    artifact.dll_sha256 = "a".repeat(64);
    assert!(verified_dll(&artifact, &zip).is_err());
    dll[68] = 0;
    artifact.dll_sha256 = digest(&dll);
    let zip = archive(&[("php_redis.dll", &dll)]);
    artifact.size_bytes = zip.len() as u64;
    artifact.sha256 = digest(&zip);
    assert!(verified_dll(&artifact, &zip).is_err());
}

#[test]
fn ignores_only_the_reviewed_yaml_attachment_for_the_exact_build() {
    let list = list_php_extensions().unwrap();
    for (php, attachment) in [("8.4", "libxml2.dll"), ("8.5", "libzstd.dll")] {
        let mut a = list
            .iter()
            .find(|a| a.name == "yaml" && a.matches(php, "nts", "x64", "vs17"))
            .unwrap()
            .clone();
        let dll = test_dll(&mut a);
        for extra in [
            "libxml2.dll",
            "libzstd.dll",
            "LIBZSTD.DLL",
            "sub/libzstd.dll",
            "other.dll",
        ] {
            let zip = archive(&[("php_yaml.dll", &dll), (extra, b"never publish")]);
            a.size_bytes = zip.len() as u64;
            a.sha256 = digest(&zip);
            let result = verified_dll(&a, &zip);
            if extra == attachment {
                assert_eq!(result.unwrap(), dll);
                let mut changed = a.clone();
                changed.version = "2.3.1".into();
                assert!(verified_dll(&changed, &zip).is_err());
            } else {
                assert!(result.is_err());
            }
        }
    }
}

#[test]
#[ignore = "requires the reviewed PECL ZIPs in MENV_EXTENSION_ARCHIVES"]
fn checks_all_reviewed_archives_offline() {
    let root = std::path::PathBuf::from(std::env::var_os("MENV_EXTENSION_ARCHIVES").unwrap());
    for a in list_php_extensions()
        .unwrap()
        .into_iter()
        .filter(|a| a.name != "imagick")
    {
        let bytes = std::fs::read(root.join(a.url.rsplit('/').next().unwrap())).unwrap();
        verified_dll(&a, &bytes).unwrap_or_else(|error| panic!("{}: {error}", a.artifact_id));
    }
}

#[test]
fn rejects_bad_runtime_bytes_and_publishes_no_unlisted_files() {
    let mut a = list_php_extensions()
        .unwrap()
        .into_iter()
        .find(|a| a.name == "imagick")
        .unwrap();
    let primary = test_dll(&mut a);
    a.runtime_files.truncate(1);
    let mut library = primary.clone();
    let name = a.runtime_files[0].name.clone();
    a.runtime_files[0].size_bytes = library.len() as u64;
    a.runtime_files[0].sha256 = digest(&library);
    for (extra, allowed) in [
        ("config/delegates.xml", true),
        ("unused.pdb", true),
        ("extra.dll", false),
        ("../escape", false),
    ] {
        let bytes = archive(&[
            ("php_imagick.dll", &primary),
            (&name, &library),
            (extra, b"ignored"),
        ]);
        a.size_bytes = bytes.len() as u64;
        a.sha256 = digest(&bytes);
        let bundle = verified_bundle(&a, &bytes);
        if allowed {
            assert_eq!(
                bundle.unwrap(),
                vec![
                    (a.dll_name.clone(), primary.clone()),
                    (name.clone(), library.clone())
                ]
            );
        } else {
            assert!(bundle.is_err());
        }
    }
    library[68] = 0;
    let bytes = archive(&[("php_imagick.dll", &primary), (&name, &library)]);
    a.size_bytes = bytes.len() as u64;
    a.sha256 = digest(&bytes);
    assert!(verified_bundle(&a, &bytes).is_err());
    a.runtime_files[0].sha256 = digest(&library);
    assert!(verified_bundle(&a, &bytes).is_err());
}

#[test]
fn imagick_requires_the_signed_bundle_and_rejects_foreign_runtime_files() {
    let list = list_php_extensions().unwrap();
    let a = list.iter().find(|a| a.name == "imagick").unwrap();
    assert_eq!(a.runtime_files.len(), 169);
    assert!(download_php_extension(a).is_err());
    for bad in [
        "../a.dll",
        "config/delegates.xml",
        "php_imagick.dll",
        "cmd.exe",
        "CORE_RL_.dll",
        "runtime.pdb",
        "CORE_RL_a:stream_.dll",
    ] {
        let mut changed = a.clone();
        changed.runtime_files[0].name = bad.to_owned();
        assert!(!changed.valid(), "{bad}");
    }
    let mut changed = a.clone();
    changed.runtime_files[0] = changed.runtime_files[1].clone();
    assert!(!changed.valid());
    let mut changed = a.clone();
    changed.runtime_files[0].sha256 = "a".repeat(64);
    assert!(download_imagick_bundle(&changed).is_err());
    let mut single = list.iter().find(|a| a.name == "redis").unwrap().clone();
    assert!(download_imagick_bundle(&single).is_err());
    single.runtime_files = a.runtime_files.clone();
    assert!(!single.valid());
}

#[test]
#[ignore = "downloads the signed Imagick ZIP from the official PHP host"]
fn downloads_and_verifies_imagick_in_memory() {
    let list = list_php_extensions().unwrap();
    let a = list
        .iter()
        .find(|a| a.name == "imagick" && a.matches("8.5", "nts", "x64", "vs17"))
        .unwrap();
    let files = download_imagick_bundle(a).unwrap();
    assert_eq!(files.len(), 170);
    assert_eq!(digest(&files[0].1), a.dll_sha256);
}

#[test]
#[ignore = "requires the six audited PECL ZIPs in MENV_IMAGICK_ARCHIVES"]
fn checks_all_imagick_archives_offline() {
    let root = std::path::PathBuf::from(std::env::var_os("MENV_IMAGICK_ARCHIVES").unwrap());
    let list = list_php_extensions().unwrap();
    let builds: Vec<_> = list.iter().filter(|a| a.name == "imagick").collect();
    assert_eq!(builds.len(), 6);
    for a in builds {
        let bytes = std::fs::read(root.join(a.url.rsplit('/').next().unwrap())).unwrap();
        let files =
            verified_bundle(a, &bytes).unwrap_or_else(|error| panic!("{}: {error}", a.artifact_id));
        assert_eq!(files.len(), 170);
        assert_eq!(files[0].0, a.dll_name);
        for ((name, data), expected) in files[1..].iter().zip(&a.runtime_files) {
            assert_eq!(name, &expected.name);
            assert_eq!(digest(data), expected.sha256);
        }
    }
}

#[test]
#[ignore = "downloads signed Redis, Xdebug and YAML ZIPs from the official PHP host"]
fn downloads_and_verifies_php_85_nts_in_memory() {
    let list = list_php_extensions().unwrap();
    for name in ["redis", "xdebug", "yaml"] {
        let a = list
            .iter()
            .find(|a| a.name == name && a.matches("8.5", "nts", "x64", "vs17"))
            .unwrap();
        assert_eq!(digest(&download_php_extension(a).unwrap()), a.dll_sha256);
    }
}
