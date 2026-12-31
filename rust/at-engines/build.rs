//! Sets `cfg(private)` when the private part (src/private) is present and AT_NO_PRIVATE is not set (M107.2) — the same sources build with or without it.
//! Turns the strategy files of `strategies/` into the list `plugins` includes (M107 step 4). A file that cannot be used is a refused entry of that list, never a failed build.
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    if let [_, c, f] = &args[..] { if c == "convert" { std::process::exit(convert(Path::new(f))) } }      // `plugins::build` tries each file in a process of its own first: a crash there is that file's refusal
    println!("cargo:rustc-check-cfg=cfg(private)");
    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=../../strategies");      // the whole folder: files put in, edited and taken out
    println!("cargo:rerun-if-env-changed=AT_NO_PRIVATE");
    let private = std::env::var_os("AT_NO_PRIVATE").is_none();
    if private && Path::new("src/private/mod.rs").exists() { println!("cargo:rustc-cfg=private") }
    let var = |k: &str| std::env::var_os(k).unwrap_or_else(|| panic!("cargo sets {k}"));
    candidates(private, &PathBuf::from(var("OUT_DIR"))).unwrap_or_else(|e| panic!("candidates: {e}"));
    let me = std::env::current_exe().expect("own path");
    let l = at_pine::plugins::build(Path::new("../../strategies"), private, &PathBuf::from(var("OUT_DIR")), &var("RUSTC"), &[me.as_os_str(), OsStr::new("convert")]).unwrap_or_else(|e| panic!("strategies/: {e}"));
    for x in l.iter().filter(|x| !x.why.is_empty()) { println!("cargo:warning=strategies/{} refused (the build goes on without it): {}", x.file, x.why.join(" / ").replace(['\n', '\r'], " ")) }
}
/// `CANDIDATES`: the at-lab candidates' names (their file names) — at-lab depends on this crate, so it cannot be asked. at-lab's tests keep the two equal.
fn candidates(private: bool, out: &Path) -> Result<(), String> {
    let dir = Path::new("../at-lab/src/candidates");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut names = vec![];
    for d in [dir.to_path_buf(), dir.join("private")].iter().filter(|d| d.as_path() == dir || private && d.is_dir()) {
        for e in std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()))? {
            let f = e.map_err(|e| format!("{}: {e}", d.display()))?.path();
            if f.extension().is_some_and(|x| x == "rs") { names.push(f.file_stem().unwrap_or_default().to_string_lossy().into_owned()) }
        }
    }
    names.retain(|n| n != "mod");
    names.sort();
    std::fs::write(out.join("candidates.rs"), format!("/// Names of the candidates written in Rust (rust/at-lab/src/candidates).\npub const CANDIDATES: &[&str] = &{names:?};\n")).map_err(|e| e.to_string())
}
fn convert(f: &Path) -> i32 {
    match std::fs::read_to_string(f) { Ok(s) => i32::from(at_pine::convert::convert_file(&f.to_string_lossy(), &s, "").is_err()), Err(e) => { eprintln!("{}: {e}", f.display()); 2 } }
}
