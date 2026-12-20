use super::*;

fn release(version: &str) -> github::Release {
    github::Release {
        version: version.to_owned(),
        prerelease: true,
        notes: "preview".into(),
        assets: Vec::new(),
    }
}

#[test]
fn an_old_release_is_not_an_update_or_a_downgrade() {
    for version in ["0.0.2", "0.0.4"] {
        let (info, plan) = inspect("0.0.4", release(version), false, |_| {
            panic!("should not fetch a manifest")
        })
        .unwrap();
        assert_eq!(info.status, "current");
        assert_eq!(info.version, "0.0.4");
        assert!(plan.is_none());
    }
}

#[test]
fn missing_manifest_never_offers_unverified_software() {
    let mut latest = release("0.0.10");
    latest.assets.push((file_name("0.0.10", true), 42));
    let (info, plan) = inspect("0.0.4", latest, true, |_| panic!("no manifest")).unwrap();
    assert_eq!(info.status, "unavailable");
    assert_eq!(info.package_kind, "installer");
    assert!(info.reason.is_some() && info.file_name.is_none() && plan.is_none());
}

#[test]
fn forged_manifest_is_not_a_download_plan() {
    let mut latest = release("1.0.0");
    latest.assets.push(("menv-update.json".into(), 2));
    latest.assets.push((file_name("1.0.0", false), 42));
    let (info, plan) = inspect("0.0.4", latest, false, |_| Ok(b"{}".to_vec())).unwrap();
    assert_eq!(info.status, "unavailable");
    assert!(plan.is_none());
}

#[test]
#[ignore = "requires locally signed preview artifacts, never executes the installer"]
fn local_signed_update_pair() {
    use std::fs;
    let source = PathBuf::from(std::env::var_os("MENV_TEST_SIGNED_PREVIEW").unwrap());
    let bytes = fs::read(source.join("menv-update.json")).unwrap();
    let manifest: Manifest = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(manifest.version, CURRENT);
    for installer in [true, false] {
        let mut latest = release(CURRENT);
        latest
            .assets
            .push(("menv-update.json".into(), bytes.len() as u64));
        latest.assets.extend(
            manifest
                .assets
                .iter()
                .map(|a| (a.file_name.clone(), a.size_bytes)),
        );
        let (info, plan) = inspect("0.0.3", latest, installer, |_| Ok(bytes.clone())).unwrap();
        assert_eq!(info.status, "available");
        let plan = plan.unwrap();
        let asset = plan.verified_asset().unwrap();
        let data = std::env::temp_dir().join("local-preview-check");
        let path = files::save(
            &data,
            CURRENT,
            &asset,
            &fs::read(source.join(&asset.file_name)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            files::cached(&data, CURRENT, &asset).unwrap().as_ref(),
            Some(&path)
        );
        println!(
            "Local simulated v0.0.3 to v{CURRENT}: {:?} {} bytes verified, no execution",
            info.package_kind, asset.size_bytes
        );
    }
}

#[test]
#[ignore = "requires an isolated test directory, signed copy of GitHub v0.0.3 metadata and live HTTPS"]
fn github_desktop_downloads() {
    use std::fs;
    assert_eq!(std::env::var("MENV_LIVE_CLIENT_UPDATE").as_deref(), Ok("1"));
    let root = std::env::temp_dir().join("client-download");
    let fixture = root
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("test-sign/menv-update.json");
    let bytes = fs::read(fixture).unwrap();
    let (current, plan) = check().unwrap();
    assert_eq!(current.status, "current");
    assert!(plan.is_none());
    println!(
        "GitHub public check: client {} is current, no automatic download",
        current.current_version
    );
    let latest = github::latest().unwrap();
    assert_eq!(latest.version, "0.0.3");
    assert!(latest.prerelease);
    let (blocked, plan) = inspect("0.0.2", latest, false, github::manifest).unwrap();
    assert_eq!(blocked.status, "unavailable");
    assert!(plan.is_none());
    println!("v0.0.3 without a published update manifest refused");
    for installer in [true, false] {
        // v0.0.3 predates the updater. Only the signed manifest is supplied locally.
        let mut latest = github::latest().unwrap();
        assert_eq!(latest.version, "0.0.3");
        latest
            .assets
            .push(("menv-update.json".into(), bytes.len() as u64));
        let (info, plan) = inspect("0.0.2", latest, installer, |_| Ok(bytes.clone())).unwrap();
        assert_eq!(info.status, "available");
        let plan = plan.unwrap();
        let mut corrupt = plan.clone();
        let mut changed: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        changed["assets"][0]["sha256"] = "a".repeat(64).into();
        corrupt.manifest = serde_json::to_vec(&changed).unwrap();
        assert!(corrupt.verified_asset().is_err());
        let cancel = AtomicBool::new(false);
        let mut received = 0;
        let path = plan
            .download(&root, &cancel, |n| {
                assert!(n >= received);
                received = n;
            })
            .unwrap();
        assert_eq!(Some(received), info.size_bytes);
        assert_eq!(
            crate::php_ini::ini_hash(&fs::read(&path).unwrap()),
            info.sha256.unwrap()
        );
        let mut reports = 0;
        assert_eq!(
            path,
            plan.download(&root, &cancel, |_| reports += 1).unwrap()
        );
        assert_eq!(reports, 1);
        if !installer {
            assert!(plan.open(&root, true).is_err());
        }
        println!(
            "GitHub v0.0.3 {}: {} bytes, signature + digest + cache verified, no execution",
            info.package_kind, received
        );
    }
}
