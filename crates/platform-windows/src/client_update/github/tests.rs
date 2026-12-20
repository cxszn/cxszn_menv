use super::*;
use serde_json::json;

fn release(tag: &str) -> serde_json::Value {
    json!({"tag_name": tag, "draft": false, "prerelease": false, "body": null, "assets": []})
}

#[test]
fn versions_are_canonical_unsigned_triples() {
    assert_eq!(version_key("0.10.3"), Some([0, 10, 3]));
    for bad in [
        "v1.2.3",
        "1.2",
        "01.2.3",
        "1.2.00",
        "+1.2.3",
        "1.2.3.4",
        "1.2.3-rc",
        "1.2.3+build",
        "1.2.4294967296",
        "1.2.3/..",
    ] {
        assert_eq!(version_key(bad), None, "{bad}");
    }
}

#[test]
fn finds_highest_version_across_pages_including_previews_and_ignores_download_urls() {
    let mut preview = release("v0.10.0");
    preview["prerelease"] = json!(true);
    preview["body"] = json!("修订说明\r\n新功能");
    preview["assets"] =
        json!([{"name": "abc", "size": 15, "browser_download_url": "https://example.invalid"}]);
    let mut draft = release("v1.0.0");
    draft["draft"] = json!(true);
    let newest = select_latest(|page| {
        let entries = match page {
            1 => vec![release("v0.9.9"); 100],
            2 => vec![
                draft.clone(),
                preview.clone(),
                release("v2.0.0-beta"),
                release("3.0.0"),
            ],
            _ => panic!("unneeded page"),
        };
        Ok(serde_json::to_vec(&entries).unwrap())
    })
    .unwrap();
    assert_eq!(newest.version, "0.10.0");
    assert!(newest.prerelease);
    assert_eq!(newest.notes, "修订说明\n新功能");
    assert_eq!(newest.assets, [("abc".to_string(), 15)]);
}

#[test]
fn empty_malformed_or_incomplete_release_lists_fail_closed() {
    assert!(select_latest(|_| Ok(b"[]".to_vec())).is_err());
    assert!(select_latest(|_| Ok(b"not-json".to_vec())).is_err());
    assert!(
        select_latest(|_| Ok(serde_json::to_vec(&vec![release("v1.0.0"); 100]).unwrap())).is_err()
    );
}

#[test]
fn notes_are_bounded_plain_text_without_signed_urls_or_control_sequences() {
    let notes = plain_notes(&format!(
        "正常\u{202e}说明\n[link](https://example.invalid/?sig=hidden)\nAuthorization: hidden\nto\u{202e}ken=hidden\n<script>hidden</script>\n{}",
        "字".repeat(4000)
    ));
    assert!(notes.starts_with("正常说明"));
    assert!(!notes.contains("hidden"));
    assert!(notes.chars().count() <= 2048);
}

#[test]
fn cancelling_a_blocked_read_takes_precedence_over_network_failure() {
    struct Interrupted(AtomicBool);
    impl Read for &Interrupted {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            self.0.store(true, Ordering::Release);
            Err(std::io::ErrorKind::TimedOut.into())
        }
    }
    let input = Interrupted(AtomicBool::new(false));
    let error = read_bytes(&input, 1..=32, &input.0, &mut |_| {}).unwrap_err();
    assert_eq!(error, PortError::Platform("OPERATION_CANCELLED".into()));
}

#[test]
fn only_our_release_asset_redirect_is_accepted() {
    let url = "https://release-assets.githubusercontent.com/github-production-release-asset/1414329377/e834a67d-4d23-487a-a60c-7d90a4be8e99?sig=sample";
    assert!(trusted_redirect(url));
    for bad in [
        url.replace("https:", "http:"),
        url.replace(".com/", ".com.evil.invalid/"),
        url.replace(".com/", ".com:8443/"),
        url.replace("//release", "//user@release"),
        url.replace("1414329377", "14143293770"),
        url.replace("e834a67d", "../e834a67d"),
        url.replace("e834a67d", "%2Fe834a67d"),
        format!("{url}#fragment"),
    ] {
        assert!(!trusted_redirect(&bad));
    }
}

#[test]
fn rejects_other_names_versions_and_sizes_before_network_access() {
    let file = "cxszn_menv_1.2.3_windows-x64.zip";
    for (version, name, size) in [
        ("1.2.3", "../x.zip", 1),
        ("1.2.4", file, 1),
        ("1.2.3", "menv-update.json", 1),
        ("1.2.3", file, 0),
        ("1.2.3", file, 128 * 1024 * 1024 + 1),
    ] {
        assert!(download(version, name, size, &AtomicBool::new(false), &mut |_| {}).is_err());
    }
    assert!(manifest("../other").is_err());
}

#[test]
fn streamed_bytes_report_progress_and_reject_truncation_overflow_or_cancellation() {
    let cancel = AtomicBool::new(false);
    let bytes = [42; 65537];
    let mut progress = Vec::new();
    let exact = 65537..=65537;
    assert_eq!(
        read_bytes(&bytes[..], exact.clone(), &cancel, &mut |n| progress
            .push(n))
        .unwrap(),
        bytes
    );
    assert_eq!(progress.last(), Some(&65537));
    assert!(progress.windows(2).all(|w| w[0] < w[1]));
    assert!(read_bytes(&bytes[..1], exact.clone(), &cancel, &mut |_| {}).is_err());
    assert!(read_bytes(&bytes[..], 1..=65536, &cancel, &mut |_| {}).is_err());
    let err = read_bytes(&bytes[..], exact, &cancel, &mut |_| {
        cancel.store(true, Ordering::Relaxed)
    })
    .unwrap_err();
    assert_eq!(err, PortError::Platform("OPERATION_CANCELLED".into()));
}
