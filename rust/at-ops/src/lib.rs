//! Tools for settlement, deploy, checks and tests (M102.4). Runs on the Mac (the host) — the only part that runs in a container is the bar-close emulator's curl (clock.rs).
pub mod chart;
pub mod ci;
pub mod clock;
/// Private part (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
mod private;
pub mod fills;
pub mod hook;
pub mod screen;
pub mod settle;
pub mod ship;
pub mod stack;
pub mod text;
pub mod tools;
pub mod tree;
pub mod watchdog;

use std::path::Path;
use std::process::{Command, Stdio};
pub type Res<T> = Result<T, String>;

/// Replaces a whole file at once — the screen (a container) never reads half of it, and the old one stays when writing dies.
pub fn replace(p: &Path, text: &str) -> Res<()> {
    use std::io::Write;
    let tmp = p.with_file_name(format!("{}.{}.tmp", p.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let r = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all())).and_then(|_| std::fs::rename(&tmp, p));
    if r.is_err() { std::fs::remove_file(&tmp).ok(); }      // the error before it is returned — a leftover temp file is overwritten by the next write
    r.map_err(|e| format!("{}: {e}", p.display()))
}
/// What is directly in a folder. An error when even one cannot be read (so that a gap does not become 'none').
pub fn ls(d: &Path) -> Res<Vec<std::path::PathBuf>> { std::fs::read_dir(d).and_then(|l| l.map(|e| e.map(|e| e.path())).collect()).map_err(|e| format!("{}: {e}", d.display())) }
/// A list of names. An error when it is empty or holds something that is not text.
pub fn names(v: &serde_json::Value, what: &str) -> Res<Vec<String>> {
    v.as_array().filter(|a| !a.is_empty()).and_then(|a| a.iter().map(|x| x.as_str().map(String::from)).collect()).ok_or_else(|| format!("{what}: not a list of names ({v})"))
}
/// Runs a program and returns its standard output. On failure an error with the end of the error output.
pub fn run(c: &mut Command) -> Res<String> {
    let what = c.get_program().to_string_lossy().into_owned();
    let o = c.stdin(Stdio::null()).output().map_err(|e| format!("{what}: {e}"))?;
    if o.status.success() { return Ok(String::from_utf8_lossy(&o.stdout).into_owned()) }
    let e = String::from_utf8_lossy(&o.stderr).into_owned();
    let last: Vec<&str> = e.lines().rev().take(5).collect();
    Err(format!("{what} failed ({}): {}", o.status, last.into_iter().rev().collect::<Vec<_>>().join("\n")))
}
pub fn sh_in(dir: &Path, cmd: &[&str]) -> Res<String> { run(Command::new(cmd[0]).args(&cmd[1..]).current_dir(dir)) }
pub fn now_s() -> f64 { at_runtime::ledger::now_s() }
/// Did a stop signal come — undo what is in progress and end.
pub fn stopped() -> bool { at_runtime::live::STOP.load(std::sync::atomic::Ordering::SeqCst) }
/// A sleep that wakes early when a signal comes.
pub fn nap(s: f64) { let t = std::time::Instant::now(); while t.elapsed().as_secs_f64() < s && !stopped() { std::thread::sleep(std::time::Duration::from_secs_f64((s - t.elapsed().as_secs_f64()).clamp(0.0, 0.5))) } }
const MAC: &str = "/opt/homebrew/opt/rustup/bin";
pub fn path_with_cargo() -> String { format!("{MAC}:{}", std::env::var("PATH").unwrap_or_default()) }
/// The cargo of rustup (not on the Mac's PATH). Build results always go inside that repository.
pub fn cargo(root: &Path) -> Command {
    let mut c = Command::new(if Path::new(MAC).exists() { format!("{MAC}/cargo") } else { "cargo".into() });
    c.current_dir(root.join("rust")).env("PATH", path_with_cargo()).env_remove("CARGO_TARGET_DIR");
    c
}
/// Root of the repository: without --root, upwards from the present folder to where config.yaml is.
pub fn root(given: Option<&String>) -> Res<std::path::PathBuf> {
    let at = match given { Some(r) => r.into(), None => std::env::current_dir().map_err(|e| e.to_string())? };
    let at = at.canonicalize().map_err(|e| format!("{}: {e}", at.display()))?;
    at.ancestors().find(|d| d.join("config.yaml").exists() && d.join("rust").is_dir()).map(Path::to_path_buf).ok_or_else(|| format!("{}: not the repository (no config.yaml)", at.display()))
}
