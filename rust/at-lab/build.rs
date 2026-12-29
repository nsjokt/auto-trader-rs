//! Sets `cfg(private)` when the private part (src/candidates/private) is present and AT_NO_PRIVATE is not set (M107.2) — the same sources build with or without it.
fn main() {
    println!("cargo:rustc-check-cfg=cfg(private)");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-env-changed=AT_NO_PRIVATE");
    if std::path::Path::new("src/candidates/private/mod.rs").exists() && std::env::var_os("AT_NO_PRIVATE").is_none() { println!("cargo:rustc-cfg=private") }
}
