//! Pine script or Python strategy file to Rust. at-pine convert <file.pine|file.py> [-o file.rs]
//! What cannot be converted gives the line number, the reason and exit code 1. Dropped drawings and fixed inputs are written into the header of the output and on the screen (stderr).
use std::process::ExitCode;

fn main() -> ExitCode { match run(&std::env::args().skip(1).collect::<Vec<_>>()) { Ok(()) => ExitCode::SUCCESS, Err(e) => { eprintln!("{e}"); ExitCode::FAILURE } } }
fn run(a: &[String]) -> Result<(), String> {
    let (src, out) = match a.iter().map(String::as_str).collect::<Vec<_>>()[..] { ["convert", src] => (src, None), ["convert", src, "-o", out] => (src, Some(out)), _ => return Err("at-pine convert <file.pine|file.py> [-o file.rs]".into()) };
    let text = std::fs::read_to_string(src).map_err(|e| format!("{src}: {e}"))?;
    let name = std::path::Path::new(src).file_name().map_or(src.into(), |n| n.to_string_lossy().replace(['\n', '\r'], " "));
    let o = at_pine::convert::convert_file(src, &text, &name).map_err(|v| format!("rejected {src}\n{}", v.iter().map(|f| format!("  {f}")).collect::<Vec<_>>().join("\n")))?;
    for d in &o.dropped { eprintln!("dropped or fixed: {d}") }
    let Some(out) = out else { print!("{}", o.code); return Ok(()) };
    std::fs::write(out, &o.code).map_err(|e| format!("{out}: {e}"))?;
    if std::fs::read_to_string(out).map_err(|e| format!("{out}: {e}"))? != o.code { return Err(format!("{out}: what was read back is not what was written")) }
    eprintln!("{out}: {} · {} · {} inputs · {} plot values", if at_pine::convert::is_python(src) { "Python".into() } else { format!("Pine v{}", o.version) }, if o.strategy { "with orders" } else { "no orders" }, o.inputs.len(), o.plots.len());
    Ok(())
}
