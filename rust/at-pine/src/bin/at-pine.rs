//! Pine 스크립트를 Rust 로. at-pine convert <파일.pine> [-o 파일.rs]
//! 못 옮기면 줄 번호와 까닭을 적고 종료 코드 1. 버린 그림·고정한 입력은 생성물 머리말과 화면(stderr)에 적는다.
use std::process::ExitCode;

fn main() -> ExitCode { match run(&std::env::args().skip(1).collect::<Vec<_>>()) { Ok(()) => ExitCode::SUCCESS, Err(e) => { eprintln!("{e}"); ExitCode::FAILURE } } }
fn run(a: &[String]) -> Result<(), String> {
    let (src, out) = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] { ["convert", src] => (src, None), ["convert", src, "-o", out] => (src, Some(out)), _ => return Err("at-pine convert <파일.pine> [-o 파일.rs]".into()) };
    let text = std::fs::read_to_string(src).map_err(|e| format!("{src}: {e}"))?;
    let name = std::path::Path::new(src).file_name().map_or(src.into(), |n| n.to_string_lossy().replace(['\n', '\r'], " "));
    let o = at_pine::convert::convert(&text, &name).map_err(|v| format!("거부 {src}\n{}", v.iter().map(|f| format!("  {f}")).collect::<Vec<_>>().join("\n")))?;
    for d in &o.dropped { eprintln!("버림·고정: {d}") }
    let Some(out) = out else { print!("{}", o.code); return Ok(()) };
    std::fs::write(out, &o.code).map_err(|e| format!("{out}: {e}"))?;
    if std::fs::read_to_string(out).map_err(|e| format!("{out}: {e}"))? != o.code { return Err(format!("{out}: 쓴 것과 읽은 것이 다름")) }
    eprintln!("{out}: Pine v{} · {} · 입력 {}개 · 그림 값 {}개", o.version, if o.strategy { "주문 있음" } else { "주문 없음" }, o.inputs.len(), o.plots.len());
    Ok(())
}
