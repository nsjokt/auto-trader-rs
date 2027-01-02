//! Strategy files (`strategies/`, at_engines::plugins) as candidates, and `at-lab plugins` — the folder with what is known about each file.
use crate::candidates::{Candidate, Set};
use crate::data::{Bars, Sym};
use crate::judge::Axis;
use crate::pine::{columns, fills};
use crate::sim::{Signals, PLAIN};
use crate::Res;
use at_engines::plugin::{rehearse, Held, EMERGENCY};
pub use at_engines::plugins::{refused, why};
use at_engines::plugins::{find, words_why, Plugin, Words, BUILT, PRIVATE};
use at_engines::spec::iso_day;
use at_pine::play::Span;
use at_pine::convert::is_python;
use at_pine::rt::Asked;
use at_pine::plugins::{files, hash, is_script, IDEA, LLM};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

/// The line `at-lab judge` ends its result file with: which content was judged, and when. A file without it is not a result that can be read back.
const MARK: &str = "- strategy file ";

/// The usable files. All share one signal function; the first parameter says which file (its place in BUILT).
pub fn candidates() -> &'static [Candidate] {
    static ALL: OnceLock<Vec<Candidate>> = OnceLock::new();
    ALL.get_or_init(|| BUILT.iter().enumerate().filter(|(_, p)| why(p).is_empty()).map(|(i, p)| Candidate { id: p.name, what: p.what, market: p.market, sets: Box::leak(Box::new([Set { name: "base", tf: p.interval, p: [i as f64, 0.0, 0.0, 0.0], rules: PLAIN }])), signal }).collect())
}
fn signal(b: &Bars, p: &[f64; 4]) -> Signals { play(&BUILT[p[0] as usize], b) }
pub fn play(x: &Plugin, b: &Bars) -> Signals {
    match x.make { None => Signals { stop: format!("{}: a rejected file", x.file), ..Default::default() }, Some(make) if x.strategy => fills(b, make), Some(make) => columns(b, make, x.long, x.short, x.exit, x.hold) }
}
/// The conditions of a strategy file that were never true on these bars, or could never be told (M110.2). None = not a strategy file.
pub fn never(id: &str, syms: &[(String, Sym)]) -> Option<Res<Vec<String>>> {
    let make = find(id)?.make?;
    Some(syms.iter().map(|(base, s)| crate::pine::asked(&s.sig, make).map_err(|e| format!("{base}: {e}"))).collect::<Res<Vec<_>>>().map(|l| dead(&l)))
}
/// One line per cause: a condition that could not be true only because a part of it never was is left out. l = the same conditions once per symbol.
pub fn dead(l: &[Vec<Asked>]) -> Vec<String> {
    let mut all: Vec<Asked> = vec![];
    for a in l.iter().flatten() {      // a function called with two kinds of values is in the code twice
        match all.iter_mut().find(|x| (x.line, x.name, x.text) == (a.line, a.name, a.text)) { Some(x) => for i in 0..3 { x.n[i] += a.n[i] }, None => all.push(a.clone()) }
    }
    all.retain(|a| a.n[2] == 0);
    let words = |s: &str| s.split(|c: char| !c.is_alphanumeric() && c != '_').map(String::from).collect::<Vec<_>>();
    let part = |a: &Asked, b: &Asked| a != b && (a.text != b.text && a.text.contains(b.text) || !b.name.is_empty() && words(a.text).iter().any(|w| w == b.name));
    let first: Vec<&Asked> = all.iter().filter(|a| !all.iter().any(|b| part(a, b))).collect();
    let first = if first.is_empty() { all.iter().collect() } else { first };      // two that wait for each other
    first.iter().map(|a| format!("line {}: {} — {}", a.line, a.text, match a.n {
        [0, ..] => "never asked on these bars: what stands before it settled it every time, or only another interval asks it".into(),
        [n, no, _] if n == no => format!("unknown: a value was missing on all {n} bars"),
        [n, no, _] => format!("false on all {n} bars{}", if no > 0 { format!(", a value was missing on {no} of them") } else { String::new() }),
    })).collect()
}
/// What the paper engine makes of a strategy file, next to its script: both must hold the same from and to the same bars, over the whole history. None = not a strategy file.
/// An emergency stop the script does not know of is counted, not failed: it is there on purpose (the user, 2026-12-30).
/// sec = its config section (null = the defaults).
pub fn axis(id: &str, sec: &serde_json::Value, syms: &[(String, Sym)]) -> Option<Axis> {
    let p = find(id)?;
    let (value, ok) = match same(p, sec, syms) { Ok(x) => x, Err(e) => (e, false) };
    Some(Axis { name: "same as the paper engine", value, rule: "every entry and exit bar of the engine's replay and of the script are the same (a stop within the bar may differ in price only). What the emergency stop closed first is only counted".into(), from: "design M107.4b", ok: Some(ok), counts: true })
}
fn same(p: &Plugin, sec: &serde_json::Value, syms: &[(String, Sym)]) -> Res<(String, bool)> {
    if !p.paper.is_empty() { return Err(format!("cannot be traded on paper — {}", p.paper.join(" · "))) }
    let stop = &sec["catastrophic_sl_pct"];
    let stop = if stop.is_null() { EMERGENCY } else { stop.as_f64().ok_or_else(|| format!("config {}.catastrophic_sl_pct is not a number ({stop})", p.name))? };
    let on = sec.get("emergency_stop").map_or(Some(true), serde_json::Value::as_bool).ok_or_else(|| format!("config {}.emergency_stop is not true or false ({})", p.name, sec["emergency_stop"]))?;
    let (mut n, mut cut, mut bad) = (0, 0, vec![]);
    for (base, s) in syms {
        let b = crate::pine::chart(&s.sig);
        let (e, l) = rehearse(p, on.then_some(stop), &b).map_err(|e| format!("{base}: {e}"))?;
        n += e.len();
        let (c, d) = differ(&e, &l, p.market == "spot", &s.sig.t);
        cut += c;
        bad.extend(d.into_iter().map(|w| format!("{base}: {w}")));
    }
    let cut = format!(" · emergency stops {cut}{}", if on { "" } else { " (off)" });
    Ok(if bad.is_empty() { (format!("all {n} holdings the same{cut}"), true) } else { (format!("different {} (engine holdings {n}{cut}) — {}", bad.len(), bad.iter().take(3).cloned().collect::<Vec<_>>().join(" · ")), false) })
}
/// (holdings the emergency stop closed before the script did, holdings only one of the two has in time order). On spot a short of the script means nothing is held.
pub fn differ(e: &[Held], s: &[Span], spot: bool, t: &[f64]) -> (usize, Vec<String>) {
    let day = |k: usize| t.get(k).map_or("end".into(), |t| { let m = (*t as i64).rem_euclid(86400) / 60; format!("{} {:02}:{:02}", iso_day((*t as i64).div_euclid(86400)), m / 60, m % 60) });
    let say = |side: i8, from: usize, to: Option<usize>| format!("{} {} ~ {}", if side > 0 { "long" } else { "short" }, day(from), to.map_or("still open".into(), day));
    let s: Vec<&Span> = s.iter().filter(|x| !spot || x.side > 0).collect();
    // the same holding; `cut` = but for an emergency stop that came first
    let cut = |h: &Held, x: &Span| h.why == "catastrophic_sl" && (x.side, x.from) == (h.side, h.from) && h.to.is_some_and(|a| x.to.is_none_or(|b| a < b));
    let pair = |h: &Held, x: &Span| (x.side, x.from, x.to) == (h.side, h.from, h.to) || cut(h, x);
    let mut out: Vec<(usize, String)> = e.iter().filter(|h| !s.iter().any(|x| pair(h, x))).map(|h| (h.from, format!("engine only {}{}", say(h.side, h.from, h.to), if h.why.is_empty() { String::new() } else { format!(" ({})", h.why) }))).collect();
    out.extend(s.iter().filter(|x| !e.iter().any(|h| pair(h, x))).map(|x| (x.from, format!("script only {}{}", say(x.side, x.from, x.to), if x.inside { " (within the bar)" } else { "" }))));
    out.sort();
    (e.iter().filter(|h| s.iter().any(|x| cut(h, x))).count(), out.into_iter().map(|x| x.1).collect())
}

/// The last line of a judgement of a strategy file ("" = the candidate is not one).
pub fn mark(id: &str, day: &str) -> String { BUILT.iter().find(|p| p.name == id).map_or(String::new(), |p| format!("{MARK}strategies/{} content {} judged on {day}\n", p.file, p.hash)) }
/// A result file → (verdict, content hash, day). Files from before M106.3 say it in Korean.
fn result(f: &Path) -> Res<(String, String, String)> {
    let t = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
    let v = t.lines().find_map(|l| l.strip_prefix("verdict: ")).and_then(|l| l.split(" · ").next()).map(|v| if v == "모름" { "unknown" } else { v }).filter(|v| ["pass", "caution", "fail", "unknown"].contains(v)).ok_or("no verdict line")?;
    let m: Vec<&str> = t.lines().last().and_then(|l| l.strip_prefix(MARK).or(l.strip_prefix("- 전략 파일 "))).map_or(vec![], |l| l.split(' ').collect());
    let ([_, "content", h, "judged", "on", day] | [_, "지문", h, "판정한", "날", day]) = m[..] else { return Err("it does not say which content was judged".into()) };
    Ok((v.into(), h.into(), day.into()))
}
/// (state, why) of one file. results = the folder `at-lab judge` writes to by default (results/lab).
pub fn state(p: &Plugin, results: &Path) -> (String, String) {
    let bad = why(p);
    if !bad.is_empty() { return ("refused".into(), bad.join(" / ")) }
    let dir = results.join(p.name);
    let list = || -> Res<Vec<std::path::PathBuf>> {
        if !dir.try_exists().map_err(|e| format!("{}: {e}", dir.display()))? { return Ok(vec![]) }
        let mut l = vec![];
        for d in at_ops::ls(&dir)?.into_iter().filter(|d| d.is_dir()) { l.extend(at_ops::ls(&d)?.into_iter().filter(|f| { let n = f.file_name().unwrap_or_default().to_string_lossy(); n.starts_with("judge_") && n.ends_with(".md") })) }
        Ok(l)
    };
    let l = match list() { Ok(l) => l, Err(e) => return ("unknown".into(), format!("could not read the verdicts: {e}")) };
    // newest judgement of each cell for this very content; anything unreadable is told, not skipped
    let (mut now, mut old, mut odd): (BTreeMap<String, (String, String)>, Vec<String>, Vec<String>) = (BTreeMap::new(), vec![], vec![]);
    for f in &l {
        let cell = f.file_stem().unwrap_or_default().to_string_lossy().trim_start_matches("judge_").to_string();
        match result(f) {
            Err(e) => odd.push(format!("{}: {e}", f.display())),
            Ok((v, h, day)) if h == p.hash => { let x = now.entry(cell).or_default(); if day >= x.0 { *x = (day, v) } }
            Ok((v, _, day)) => old.push(format!("{v} {day} {cell}")),
        }
    }
    let odd = if odd.is_empty() { String::new() } else { format!("unreadable verdict files {}: {}", odd.len(), odd.join(" · ")) };
    if !now.is_empty() {
        let cells: Vec<String> = now.iter().map(|(c, (_, v))| format!("{c} {v}")).collect();
        let mut s: Vec<String> = now.values().map(|(d, v)| format!("judged {v} {d}")).collect();
        s.sort();
        s.dedup();
        return (s.join(", "), [cells.join(" · "), odd].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" / "));
    }
    if !odd.is_empty() { return ("unknown".into(), odd) }
    if !old.is_empty() { old.sort(); return ("changed since the judgement".into(), format!("verdicts on older content: {}", old.join(" · "))) }
    ("ready".into(), String::new())
}
/// Files put in, edited or taken out after this program was built — the table would not be about the folder.
pub fn moved(l: &[Plugin], words: &[Words], dir: &Path) -> Res<Vec<String>> {
    let mut have: BTreeMap<String, String> = BTreeMap::new();
    for (f, p) in files(dir, PRIVATE)?.into_iter().filter(|f| is_script(&f.0) || f.0.ends_with(LLM)) { have.insert(f, std::fs::read(&p).map_or(String::new(), |b| hash(&b))); }      // unreadable = the same empty hash the build gave it
    let mut out: Vec<String> = l.iter().map(|p| (p.file, p.hash)).chain(words.iter().map(|w| (w.file, w.hash))).filter(|p| !p.0.is_empty()).filter_map(|(f, was)| match have.remove(f) { None => Some(format!("{f} taken out")), Some(h) if h != was => Some(format!("{f} edited")), _ => None }).collect();
    out.extend(have.into_keys().map(|f| format!("{f} put in")));
    Ok(out)
}
/// The table and the verdict line; false = something is refused or the folder is not the one this program was built from.
pub fn table(l: &[Plugin], words: &[Words], root: &Path) -> Res<(String, bool)> {
    let dir = root.join("strategies");
    let (rows, moved): (Vec<_>, _) = (l.iter().map(|p| (p, state(p, &root.join("results/lab")))).collect(), moved(l, words, &dir)?);
    let on = if words.is_empty() { serde_json::Value::Null } else { at_runtime::yaml::config(&root.join("config.yaml"))?["llm_ledgers"].clone() };
    let worded: Vec<(&Words, Vec<String>)> = words.iter().map(|w| (w, words_why(w))).collect();
    let mut out = "| file | form | market | interval | state | why | paper trading |\n|---|---|---|---|---|---|---|\n".to_string();
    for (p, (s, w)) in &rows { out += &format!("| strategies/{} | {} | {} | {} | {s} | {} | {} |\n", p.file, format!("{}{}", if is_python(p.file) { "python" } else { "pine" }, if !p.why.is_empty() { "" } else if p.strategy { " strategy()" } else { " indicator()" }), p.market, p.interval, w.replace(['|', '\n'], " "), if s == "refused" { "—".into() } else if p.paper.is_empty() { "yes".into() } else { format!("no — {}", p.paper.join(" · ").replace(['|', '\n'], " ")) }) }
    for (w, bad) in &worded {
        let state = if !bad.is_empty() { "refused" } else if on.as_array().is_some_and(|l| l.iter().any(|n| n == w.name)) { "switched on" } else { "ready" };
        out += &format!("| strategies/{} | instruction to the model | perp | 4h | {state} | {} | never — virtual ledger only |\n", w.file, bad.join(" / ").replace(['|', '\n'], " "));
    }
    let all = files(&dir, PRIVATE)?;
    for l in crate::idea::open(root, &all)? { out += &format!("{l}\n") }
    let other: Vec<String> = all.into_iter().map(|f| f.0).filter(|f| !is_script(f) && !f.ends_with(IDEA) && !f.ends_with(LLM)).collect();
    if !other.is_empty() { out += &format!("not read (only .pine, .py, .idea.md and .llm.md are): {}\n", other.join(" · ")) }
    if !moved.is_empty() { out += &format!("files changed after this program was built — build it again: {}\n", moved.join(" · ")) }
    let n = |w: &str| rows.iter().filter(|r| r.1 .0.starts_with(w)).count();
    let refused = n("refused") + worded.iter().filter(|w| !w.1.is_empty()).count();
    let ok = refused == 0 && moved.is_empty();
    Ok((format!("{out}verdict: {} — files {} · refused {} · ready {} · judged {} · changed {} · unknown {}{}", if ok { "pass" } else { "fail" }, rows.len() + words.len(), refused, n("ready") + worded.iter().filter(|w| w.1.is_empty()).count(), n("judged"), n("changed"), n("unknown"), if moved.is_empty() { String::new() } else { format!(" · to build again {}", moved.len()) }), ok))
}
