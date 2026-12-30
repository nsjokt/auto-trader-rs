//! Strategy files (`strategies/`, at_engines::plugins) as candidates, and `at-lab plugins` — the folder with what is known about each file.
use crate::candidates::{Candidate, Set};
use crate::data::{Bars, Sym};
use crate::judge::Axis;
use crate::pine::{columns, fills};
use crate::sim::{Signals, PLAIN};
use crate::Res;
use at_engines::plugin::{rehearse, Held, EMERGENCY};
pub use at_engines::plugins::{refused, why};
use at_engines::plugins::{find, Plugin, BUILT, PRIVATE};
use at_engines::spec::iso_day;
use at_pine::play::Span;
use at_pine::plugins::{files, hash, is_pine};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

/// The line `at-lab judge` ends its result file with: which content was judged, and when. A file without it is not a result that can be read back.
const MARK: &str = "- 전략 파일 ";

/// The usable files. All share one signal function; the first parameter says which file (its place in BUILT).
pub fn candidates() -> &'static [Candidate] {
    static ALL: OnceLock<Vec<Candidate>> = OnceLock::new();
    ALL.get_or_init(|| BUILT.iter().enumerate().filter(|(_, p)| why(p).is_empty()).map(|(i, p)| Candidate { id: p.name, what: p.what, market: p.market, sets: Box::leak(Box::new([Set { name: "base", tf: p.interval, p: [i as f64, 0.0, 0.0, 0.0], rules: PLAIN }])), signal }).collect())
}
fn signal(b: &Bars, p: &[f64; 4]) -> Signals { play(&BUILT[p[0] as usize], b) }
pub fn play(x: &Plugin, b: &Bars) -> Signals {
    match x.make { None => Signals { stop: format!("{}: 거부된 파일", x.file), ..Default::default() }, Some(make) if x.strategy => fills(b, make), Some(make) => columns(b, make, x.long, x.short, x.exit, x.hold) }
}
/// What the paper engine makes of a strategy file, next to its script: both must hold the same from and to the same bars, over the whole history. None = not a strategy file.
/// An emergency stop the script does not know of is counted, not failed: it is there on purpose (the user, 2026-12-30).
/// sec = its config section (null = the defaults).
pub fn axis(id: &str, sec: &serde_json::Value, syms: &[(String, Sym)]) -> Option<Axis> {
    let p = find(id)?;
    let (value, ok) = match same(p, sec, syms) { Ok(x) => x, Err(e) => (e, false) };
    Some(Axis { name: "모의매매 엔진과 같음", value, rule: "엔진 재생과 스크립트가 들고 난 봉이 모두 같음(봉 안 손절은 가격만 다를 수 있다). 비상 손절로 먼저 닫은 것은 세기만 한다".into(), from: "설계 M107.4b", ok: Some(ok) })
}
fn same(p: &Plugin, sec: &serde_json::Value, syms: &[(String, Sym)]) -> Res<(String, bool)> {
    if !p.paper.is_empty() { return Err(format!("모의매매 불가 — {}", p.paper.join(" · "))) }
    let stop = &sec["catastrophic_sl_pct"];
    let stop = if stop.is_null() { EMERGENCY } else { stop.as_f64().ok_or_else(|| format!("설정 {}.catastrophic_sl_pct 가 수가 아님({stop})", p.name))? };
    let on = sec.get("emergency_stop").map_or(Some(true), serde_json::Value::as_bool).ok_or_else(|| format!("설정 {}.emergency_stop 이 true·false 가 아님({})", p.name, sec["emergency_stop"]))?;
    let (mut n, mut cut, mut bad) = (0, 0, vec![]);
    for (base, s) in syms {
        let b = crate::pine::chart(&s.sig);
        let (e, l) = rehearse(p, on.then_some(stop), &b).map_err(|e| format!("{base}: {e}"))?;
        n += e.len();
        let (c, d) = differ(&e, &l, p.market == "spot", &s.sig.t);
        cut += c;
        bad.extend(d.into_iter().map(|w| format!("{base} {w}")));
    }
    let cut = format!(" · 비상 손절 {cut}건{}", if on { "" } else { "(끔)" });
    Ok(if bad.is_empty() { (format!("보유 {n}건 모두 같음{cut}"), true) } else { (format!("다른 것 {} (엔진 보유 {n}건{cut}) — {}", bad.len(), bad.iter().take(3).cloned().collect::<Vec<_>>().join(" · ")), false) })
}
/// (holdings the emergency stop closed before the script did, holdings only one of the two has in time order). On spot a short of the script means nothing is held.
pub fn differ(e: &[Held], s: &[Span], spot: bool, t: &[f64]) -> (usize, Vec<String>) {
    let day = |k: usize| t.get(k).map_or("끝".into(), |t| { let m = (*t as i64).rem_euclid(86400) / 60; format!("{} {:02}:{:02}", iso_day((*t as i64).div_euclid(86400)), m / 60, m % 60) });
    let say = |side: i8, from: usize, to: Option<usize>| format!("{} {} ~ {}", if side > 0 { "롱" } else { "숏" }, day(from), to.map_or("아직".into(), day));
    let s: Vec<&Span> = s.iter().filter(|x| !spot || x.side > 0).collect();
    // the same holding; `cut` = but for an emergency stop that came first
    let cut = |h: &Held, x: &Span| h.why == "catastrophic_sl" && (x.side, x.from) == (h.side, h.from) && h.to.is_some_and(|a| x.to.is_none_or(|b| a < b));
    let pair = |h: &Held, x: &Span| (x.side, x.from, x.to) == (h.side, h.from, h.to) || cut(h, x);
    let mut out: Vec<(usize, String)> = e.iter().filter(|h| !s.iter().any(|x| pair(h, x))).map(|h| (h.from, format!("엔진만 {}{}", say(h.side, h.from, h.to), if h.why.is_empty() { String::new() } else { format!("({})", h.why) }))).collect();
    out.extend(s.iter().filter(|x| !e.iter().any(|h| pair(h, x))).map(|x| (x.from, format!("스크립트만 {}{}", say(x.side, x.from, x.to), if x.inside { "(봉 안)" } else { "" }))));
    out.sort();
    (e.iter().filter(|h| s.iter().any(|x| cut(h, x))).count(), out.into_iter().map(|x| x.1).collect())
}

/// The last line of a judgement of a strategy file ("" = the candidate is not one).
pub fn mark(id: &str, day: &str) -> String { BUILT.iter().find(|p| p.name == id).map_or(String::new(), |p| format!("{MARK}strategies/{} 지문 {} 판정한 날 {day}\n", p.file, p.hash)) }
/// A result file → (verdict, content hash, day).
fn result(f: &Path) -> Res<(String, String, String)> {
    let t = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
    let v = t.lines().find_map(|l| l.strip_prefix("verdict: ")).and_then(|l| l.split(" · ").next()).filter(|v| ["pass", "caution", "fail", "모름"].contains(v)).ok_or("verdict 줄이 없음")?;
    let m: Vec<&str> = t.lines().last().and_then(|l| l.strip_prefix(MARK)).map_or(vec![], |l| l.split(' ').collect());
    let [_, "지문", h, "판정한", "날", day] = m[..] else { return Err("어느 내용을 판정했는지 적혀 있지 않음".into()) };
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
    let l = match list() { Ok(l) => l, Err(e) => return ("unknown".into(), format!("판정 결과를 못 읽음: {e}")) };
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
    let odd = if odd.is_empty() { String::new() } else { format!("못 읽는 판정 파일 {}: {}", odd.len(), odd.join(" · ")) };
    if !now.is_empty() {
        let cells: Vec<String> = now.iter().map(|(c, (_, v))| format!("{c} {v}")).collect();
        let mut s: Vec<String> = now.values().map(|(d, v)| format!("judged {v} {d}")).collect();
        s.sort();
        s.dedup();
        return (s.join(", "), [cells.join(" · "), odd].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" / "));
    }
    if !odd.is_empty() { return ("unknown".into(), odd) }
    if !old.is_empty() { old.sort(); return ("changed since the judgement".into(), format!("옛 내용의 판정: {}", old.join(" · "))) }
    ("ready".into(), String::new())
}
/// Files put in, edited or taken out after this program was built — the table would not be about the folder.
pub fn moved(l: &[Plugin], dir: &Path) -> Res<Vec<String>> {
    let mut have: BTreeMap<String, String> = BTreeMap::new();
    for (f, p) in files(dir, PRIVATE)?.into_iter().filter(|f| is_pine(&f.0)) { have.insert(f, std::fs::read(&p).map_or(String::new(), |b| hash(&b))); }      // unreadable = the same empty hash the build gave it
    let mut out: Vec<String> = l.iter().filter(|p| !p.file.is_empty()).filter_map(|p| match have.remove(p.file) { None => Some(format!("{} 뺌", p.file)), Some(h) if h != p.hash => Some(format!("{} 고침", p.file)), _ => None }).collect();
    out.extend(have.into_keys().map(|f| format!("{f} 넣음")));
    Ok(out)
}
/// The table and the verdict line; false = something is refused or the folder is not the one this program was built from.
pub fn table(l: &[Plugin], root: &Path) -> Res<(String, bool)> {
    let dir = root.join("strategies");
    let (rows, moved): (Vec<_>, _) = (l.iter().map(|p| (p, state(p, &root.join("results/lab")))).collect(), moved(l, &dir)?);
    let mut out = "| 파일 | 꼴 | 시장 | 주기 | 상태 | 까닭 | 모의매매 |\n|---|---|---|---|---|---|---|\n".to_string();
    for (p, (s, w)) in &rows { out += &format!("| strategies/{} | {} | {} | {} | {s} | {} | {} |\n", p.file, if p.why.is_empty() { if p.strategy { "pine strategy()" } else { "pine indicator()" } } else { "pine" }, p.market, p.interval, w.replace(['|', '\n'], " "), if s == "refused" { "—".into() } else if p.paper.is_empty() { "가능".into() } else { format!("불가 — {}", p.paper.join(" · ").replace(['|', '\n'], " ")) }) }
    let other: Vec<String> = files(&dir, PRIVATE)?.into_iter().map(|f| f.0).filter(|f| !is_pine(f)).collect();
    if !other.is_empty() { out += &format!("읽지 않은 것(.pine 만 읽는다): {}\n", other.join(" · ")) }
    if !moved.is_empty() { out += &format!("이 프로그램을 빌드한 뒤 바뀐 파일 — 다시 빌드할 것: {}\n", moved.join(" · ")) }
    let n = |w: &str| rows.iter().filter(|r| r.1 .0.starts_with(w)).count();
    let ok = n("refused") == 0 && moved.is_empty();
    Ok((format!("{out}verdict: {} — 파일 {} · refused {} · ready {} · judged {} · changed {} · unknown {}{}", if ok { "pass" } else { "fail" }, rows.len(), n("refused"), n("ready"), n("judged"), n("changed"), n("unknown"), if moved.is_empty() { String::new() } else { format!(" · 다시 빌드할 것 {}", moved.len()) }), ok))
}
