use std::{env, ffi::OsStr, fs, io, path::Path, process::Command};

fn main() {
    tauri_build::build();
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        stage_composer_if_present();
    }
}

fn stage_composer_if_present() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .expect("workspace root");
    let cache = root.join("runtime-cache/composer/composer.phar");
    let verifier = "scripts/catalog/prepare-composer.mjs";
    println!("cargo:rerun-if-changed={}", cache.display());
    for input in [
        verifier,
        "catalog/manifests/composer-official.json",
        "catalog/trust/runtime-root.json",
        "catalog/trust/composer-releases.pub",
        "apps/tauri/package.json",
        "packages/core/src/hash.ts",
    ] {
        println!("cargo:rerun-if-changed={}", root.join(input).display());
    }
    match fs::symlink_metadata(&cache) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("could not inspect Composer build cache: {error}"),
    }
    let verified = Command::new("node")
        .arg(verifier)
        .arg("--verify")
        .current_dir(root)
        .status()
        .expect("run Node.js to verify the prepared Composer build cache");
    assert!(
        verified.success(),
        "Composer build cache verification failed"
    );

    let out_dir = env::var_os("OUT_DIR").expect("Cargo OUT_DIR");
    let profile_dir = Path::new(&out_dir)
        .ancestors()
        .find(|path| path.file_name() == Some(OsStr::new("build")))
        .and_then(Path::parent)
        .expect("Cargo profile directory");
    fs::copy(cache, profile_dir.join("composer.phar"))
        .expect("stage verified Composer PHAR beside the Cargo binaries");
}
