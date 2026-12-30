//! 결산·배포·점검·시험 도구(M102.4). 맥(호스트)에서 돈다 — 컨테이너 안에서 도는 것은 봉 마감 에뮬레이터의 curl 하나(clock.rs).
pub mod clock;
/// Private part (M107.2) — present in the operating repository only; build.rs sets `cfg(private)` when the folder is there.
#[cfg(private)]
mod private;
pub mod hook;
pub mod screen;
pub mod settle;
pub mod stack;
pub mod text;
pub mod tools;
pub mod tree;
pub mod watchdog;

use std::path::Path;
use std::process::{Command, Stdio};
pub type Res<T> = Result<T, String>;

/// 파일을 통째로 바꾼다 — 화면(컨테이너)이 반쪽을 읽지 않고, 쓰다 죽어도 옛것이 남는다.
pub fn replace(p: &Path, text: &str) -> Res<()> {
    use std::io::Write;
    let tmp = p.with_file_name(format!("{}.{}.tmp", p.file_name().unwrap_or_default().to_string_lossy(), std::process::id()));
    let r = std::fs::File::create(&tmp).and_then(|mut f| f.write_all(text.as_bytes()).and_then(|_| f.sync_all())).and_then(|_| std::fs::rename(&tmp, p));
    if r.is_err() { std::fs::remove_file(&tmp).ok(); }      // 앞의 오류를 돌려준다 — 남은 임시 파일은 다음 쓰기가 덮는다
    r.map_err(|e| format!("{}: {e}", p.display()))
}
/// 폴더 바로 밑의 것들. 하나라도 못 읽으면 오류(빠진 채로 '없음' 이 되지 않게).
pub fn ls(d: &Path) -> Res<Vec<std::path::PathBuf>> { std::fs::read_dir(d).and_then(|l| l.map(|e| e.map(|e| e.path())).collect()).map_err(|e| format!("{}: {e}", d.display())) }
/// 이름 목록. 비었거나 글자가 아닌 것이 섞이면 오류.
pub fn names(v: &serde_json::Value, what: &str) -> Res<Vec<String>> {
    v.as_array().filter(|a| !a.is_empty()).and_then(|a| a.iter().map(|x| x.as_str().map(String::from)).collect()).ok_or_else(|| format!("{what}: not a list of names ({v})"))
}
/// 프로그램을 돌려 표준 출력을 돌려준다. 실패하면 오류 출력의 끝을 담은 오류.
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
/// 멈춤 신호를 받았나 — 하던 것을 되돌리고 끝낸다.
pub fn stopped() -> bool { at_runtime::live::STOP.load(std::sync::atomic::Ordering::SeqCst) }
/// 신호가 오면 일찍 깨는 잠.
pub fn nap(s: f64) { let t = std::time::Instant::now(); while t.elapsed().as_secs_f64() < s && !stopped() { std::thread::sleep(std::time::Duration::from_secs_f64((s - t.elapsed().as_secs_f64()).clamp(0.0, 0.5))) } }
const MAC: &str = "/opt/homebrew/opt/rustup/bin";
pub fn path_with_cargo() -> String { format!("{MAC}:{}", std::env::var("PATH").unwrap_or_default()) }
/// rustup 의 cargo(맥에서는 PATH 에 없다). 빌드 결과는 늘 그 저장소 안에.
pub fn cargo(root: &Path) -> Command {
    let mut c = Command::new(if Path::new(MAC).exists() { format!("{MAC}/cargo") } else { "cargo".into() });
    c.current_dir(root.join("rust")).env("PATH", path_with_cargo()).env_remove("CARGO_TARGET_DIR");
    c
}
/// 저장소 뿌리: --root 가 없으면 지금 폴더에서 위로 config.yaml 이 있는 곳.
pub fn root(given: Option<&String>) -> Res<std::path::PathBuf> {
    let at = match given { Some(r) => r.into(), None => std::env::current_dir().map_err(|e| e.to_string())? };
    let at = at.canonicalize().map_err(|e| format!("{}: {e}", at.display()))?;
    at.ancestors().find(|d| d.join("config.yaml").exists() && d.join("rust").is_dir()).map(Path::to_path_buf).ok_or_else(|| format!("{}: not the repository (no config.yaml)", at.display()))
}
