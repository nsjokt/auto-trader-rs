//! A new, empty folder for one test. Shared by the tests of every crate: `#[path = "../../testkit/temp.rs"] mod temp;`
pub fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("{}_{name}_{}", env!("CARGO_CRATE_NAME"), std::process::id()));      // the crate name of a test = its file
    if d.exists() { std::fs::remove_dir_all(&d).unwrap() }      // left by a run that was killed
    std::fs::create_dir_all(&d).unwrap();
    d
}
