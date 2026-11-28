use std::path::Path;

fn main() {
    embuild::espidf::sysenv::output();

    // Credentials: src/secrets.rs (git-ignored) if present, else empty defaults
    // from src/secrets.example.rs. They are copied into NVS on first boot.
    // PULL_NO_SECRETS=1 (tools/ota-release.sh): always the empty defaults, so
    // images published on the update host carry no credentials.
    let out = std::env::var("OUT_DIR").unwrap();
    let no_secrets = std::env::var("PULL_NO_SECRETS").is_ok_and(|v| v == "1");
    // PULL_SECRETS_FILE: another secrets file (a bench board on another server);
    // PULL_FORCE_SERVER=1: its server and token replace the stored ones once.
    let other = std::env::var("PULL_SECRETS_FILE").ok().filter(|f| !f.is_empty());
    let src = match &other {
        _ if no_secrets => "src/secrets.example.rs".to_string(),
        Some(f) => f.clone(),
        None if Path::new("src/secrets.rs").exists() => "src/secrets.rs".to_string(),
        None => "src/secrets.example.rs".to_string(),
    };
    let force = !no_secrets && std::env::var("PULL_FORCE_SERVER").is_ok_and(|v| v == "1");
    println!("cargo:rustc-env=PULL_FORCE_SERVER={}", if force { "1" } else { "0" });
    println!("cargo:rerun-if-env-changed=PULL_NO_SECRETS");
    println!("cargo:rerun-if-env-changed=PULL_SECRETS_FILE");
    println!("cargo:rerun-if-env-changed=PULL_FORCE_SERVER");
    println!("cargo:rerun-if-changed={src}");
    println!("cargo:rerun-if-changed=src/secrets.rs");
    println!("cargo:rerun-if-changed=src/secrets.example.rs");
    std::fs::copy(&src, Path::new(&out).join("secrets.rs")).expect("copy secrets");

    // The build number comes from the version (pull_core::update::build_number,
    // called at run time): refuse here a version it cannot read.
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let parts: Vec<Option<u32>> = version.split('.').map(|p| p.parse().ok().filter(|n| *n <= 999)).collect();
    assert!(
        parts.len() == 3 && parts.iter().all(Option::is_some),
        "version {version:?}: must be x.y.z, each part 0-999 (it becomes the build number)"
    );
}
