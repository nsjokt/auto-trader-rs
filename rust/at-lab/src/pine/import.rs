//! at-lab import — one Pine file into a candidate: convert → generated file (pine/<name>.rs) + thin candidate (candidates/<name>.rs) → register → build. When it does not build, everything is put back.
use crate::Res;
use at_pine::convert::convert;
use at_pine::plugins::Pick;
use std::path::{Path, PathBuf};

/// long, short, exit = plot conditions that serve as the signals of an indicator() (columns). hold = number of bars.
#[derive(Default)]
pub struct Ask { pub from: PathBuf, pub root: PathBuf, pub name: String, pub long: String, pub short: String, pub exit: String, pub hold: usize }

/// File name → module name.
pub fn name(p: &Path) -> String {
    let s: String = p.file_stem().unwrap_or_default().to_string_lossy().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let s = s.split('_').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("_");
    if s.starts_with(|c: char| c.is_ascii_alphabetic()) { s } else { format!("p_{s}") }
}
/// The two texts written → (generated file, thin candidate).
pub fn texts(a: &Ask, src: &str) -> Res<(String, String)> {
    let o = convert(src, &a.from.file_name().unwrap_or_default().to_string_lossy()).map_err(|v| format!("rejected in {} places\n{}", v.len(), v.iter().map(|f| format!("  {f}")).collect::<Vec<_>>().join("\n")))?;
    Pick { long: a.long.clone(), short: a.short.clone(), exit: a.exit.clone(), hold: a.hold }.check(&o, "--")?;
    let make = "|s, tf, f| it::Pine::new(s, tf, f, it::Inputs::default())";
    let body = if o.strategy { format!("pine::fills(b, {make})") } else {
        format!("pine::columns(b, {make}, {:?}, {:?}, {:?}, {})", a.long, a.short, a.exit, a.hold)
    };
    let what = if o.strategy { "imported Pine strategy (its own entries and exits)" } else { "imported Pine indicator (chosen conditions)" };
    let thin = format!("//! Imported Pine script — written by at-lab import. Decisions = crate::pine::{n} (generated, not edited by hand).\nuse super::{{Candidate, Set}};\nuse crate::data::Bars;\nuse crate::pine::{{self, {n} as it}};\nuse crate::sim::{{Signals, PLAIN}};\n\npub static IT: Candidate = Candidate {{ id: \"{n}\", what: \"{what}\", market: \"\", sets: &[Set {{ name: \"base\", tf: \"\", p: [0.0; 4], rules: PLAIN }}], signal }};\n\nfn signal(b: &Bars, _: &[f64; 4]) -> Signals {{ {body} }}\n", n = a.name);
    Ok((o.code, thin))
}
/// The two mod.rs with the registration lines in → (pine, candidates).
pub fn registered(name: &str, pine: &str, cands: &str) -> Res<(String, String)> {
    let line = format!("pub mod {name};");
    let again = |t: &str| t.lines().any(|l| l.trim() == line);
    if again(pine) || again(cands) { return Err(format!("there is a candidate {name} already — another name with --name")) }
    let (a, b) = ("// generated modules below — at-lab import writes one line each\n", "pub static ALL: &[&Candidate] = &[");
    if pine.matches(a).count() != 1 || cands.matches(b).count() != 1 { return Err("could not find the place to register in mod.rs".into()) }
    Ok((pine.replace(a, &format!("{a}{line}\n")), cands.replace(b, &format!("{line}\n{b}&{name}::IT, "))))
}
/// Writes the four files and builds. On failure everything goes back to the start.
pub fn go(a: &Ask) -> Res<()> {
    let src = std::fs::read(&a.from).map_err(|e| format!("{}: {e}", a.from.display()))?;
    let (code, thin) = texts(a, &String::from_utf8_lossy(&src))?;
    let dir = a.root.join("rust/at-lab/src");
    let (pm, cm) = (dir.join("pine/mod.rs"), dir.join("candidates/mod.rs"));
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    if crate::candidates::find(&a.name).is_some() { return Err(format!("there is a candidate {} already — another name with --name", a.name)) }      // also one mod.rs does not list (private/)
    let (pine, cands) = (read(&pm)?, read(&cm)?);
    let (np, nc) = registered(&a.name, &pine, &cands)?;
    let own = [dir.join(format!("pine/{}.rs", a.name)), dir.join(format!("candidates/{}.rs", a.name))];
    if let Some(p) = own.iter().find(|p| p.exists()) { return Err(format!("{} is there already — another name with --name", p.display())) }
    let write = || -> Res<()> {
        for (p, t) in [(&own[0], &code), (&own[1], &thin), (&pm, &np), (&cm, &nc)] { at_ops::replace(p, t)? }
        let o = at_ops::cargo(&a.root).args(["build", "--release", "-q", "-p", "at-lab"]).output().map_err(|e| format!("cargo: {e}"))?;
        if o.status.success() { Ok(()) } else { Err(format!("build failed\n{}", String::from_utf8_lossy(&o.stderr).lines().filter(|l| l.starts_with("error")).take(5).collect::<Vec<_>>().join("\n"))) }
    };
    write().map_err(|e| {
        let mut left: Vec<String> = [(&pm, &pine), (&cm, &cands)].iter().filter_map(|(p, t)| at_ops::replace(p, t).err()).collect();
        left.extend(own.iter().filter(|p| p.exists()).filter_map(|p| std::fs::remove_file(p).err().map(|e| format!("{}: {e}", p.display()))));
        if left.is_empty() { format!("{e}\n(the files were put back)") } else { format!("{e}\nfiles that could not be put back: {}", left.join(" · ")) }
    })
}
