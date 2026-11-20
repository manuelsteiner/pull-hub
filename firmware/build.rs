use std::path::Path;

fn main() {
    embuild::espidf::sysenv::output();

    // Credentials: src/secrets.rs (git-ignored) if present, else empty defaults
    // from src/secrets.example.rs. They are copied into NVS on first boot.
    let out = std::env::var("OUT_DIR").unwrap();
    let src = if Path::new("src/secrets.rs").exists() { "src/secrets.rs" } else { "src/secrets.example.rs" };
    println!("cargo:rerun-if-changed=src/secrets.rs");
    println!("cargo:rerun-if-changed=src/secrets.example.rs");
    std::fs::copy(src, Path::new(&out).join("secrets.rs")).expect("copy secrets");
}
