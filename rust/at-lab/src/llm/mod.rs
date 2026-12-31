//! LLM trading research (M105) — "what more must it be shown to decide better". Registered document = docs/2026-12-28-m105-llm-rnd-design.md. Apart from the four live ledgers: their code, prompts and profits are not touched.
pub mod ask;
pub mod prompt;
pub mod raw;
pub mod score;
pub mod words;

use crate::Res;
use ask::Job;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Registered cycles (ms): selection span = 180 from 2026-11-01 00:02, confirmation span = 156 from 12-01 00:02. Every 4 hours.
pub fn select() -> Vec<i64> { (0..180).map(|k| 1_793_491_320_000 + k * STEP).collect() }
pub fn confirm() -> Vec<i64> { (0..156).map(|k| 1_796_083_320_000 + k * STEP).collect() }
const STEP: i64 = 4 * raw::HOUR;

/// What one calculation takes: name · bars it can use · number of periods · can it show several values.
const CALCS: [(&str, &[&str], usize, bool); 18] = [
    ("bars", BARS, 1, true), ("funding", &["8h"], 1, true), ("oi_level", &["5m"], 1, false), ("long_short", &["5m"], 1, false), ("fear_greed", &["1d"], 1, false),
    ("ema_gap", BARS, 2, false), ("supertrend", BARS, 2, false), ("adx", BARS, 1, false), ("rsi", BARS, 1, true), ("macd", BARS, 3, true),
    ("atr", BARS, 1, false), ("bollinger", BARS, 2, false), ("volume", BARS, 1, false),
    ("oi_change", &["5m"], 3, false), ("long_short_change", &["5m"], 2, false), ("taker_change", &["5m"], 2, false), ("vs_avg", &["1h"], 3, false), ("kimp", &["1h"], 1, false),
];
const BARS: &[&str] = &["4h", "1d"];

#[derive(Clone, Debug)]
pub struct Line { pub calc: String, pub tf: String, pub period: Vec<f64>, pub show: usize }
#[derive(Clone, Debug)]
pub struct Bundle { pub name: String, pub note: String, pub lines: Vec<Line>, pub rule: Option<Rule> }
/// Simple rule of a trial bundle: one cell (the last value if it is a list, a.b = an inner cell) in `long` = long, in `short` = short, in neither = rest.
#[derive(Clone, Debug)]
pub struct Rule { pub cell: String, pub long: (char, String), pub short: (char, String) }
/// shuffled = the bundles except base take the values of another cycle (if meaningless values come out as 'helpful' too, the measure is wrong).
#[derive(Clone, Debug)]
pub struct Variant { pub name: String, pub show: Vec<String>, pub shuffled: bool }
#[derive(Clone, Debug)]
pub struct Config { pub calls_total: usize, pub bundles: Vec<Bundle>, pub variants: Vec<Variant> }

impl Config {
    pub fn read(root: &Path) -> Res<Config> { let p = root.join("config/llm_variants.yaml"); Config::parse(&at_runtime::yaml::read(&p)?).map_err(|e| format!("{}: {e}", p.display())) }
    pub fn parse(v: &Value) -> Res<Config> {
        only(v, "config", &["calls_total", "bundles", "variants"])?;
        let bundles = list(v, "bundles")?.iter().map(|b| {
            only(b, b["name"].as_str().unwrap_or("a bundle without a name"), &["name", "note", "lines"])?;
            bundle(b)
        }).collect::<Res<Vec<_>>>()?;
        let variants = list(v, "variants")?.iter().map(|x| {
            let name = text(x, "name")?;
            only(x, &name, &["name", "show", "shuffled"])?;
            let show = at_ops::names(&x["show"], &name)?;
            if let Some(b) = show.iter().find(|s| !bundles.iter().any(|b| b.name == **s)) { return Err(format!("{name}: unknown bundle {b}")) }
            Ok(Variant { show, shuffled: x["shuffled"].as_bool().ok_or_else(|| format!("{name}: shuffled is not true or false"))?, name })
        }).collect::<Res<Vec<_>>>()?;
        twice(bundles.iter().map(|b| &b.name))?;
        twice(variants.iter().map(|x| &x.name))?;
        for x in &variants { twice(x.show.iter())? }
        Ok(Config { calls_total: v["calls_total"].as_u64().ok_or("calls_total is not a number")? as usize, bundles, variants })
    }
    /// Trial bundles (config/llm_trials.yaml) = the fixed base + one bundle each. They do not enter the fixed comparison (llm_variants.yaml).
    pub fn trials(&self, root: &Path) -> Res<Config> { let p = root.join("config/llm_trials.yaml"); self.with_trials(&at_runtime::yaml::read(&p)?).map_err(|e| format!("{}: {e}", p.display())) }
    pub fn with_trials(&self, v: &Value) -> Res<Config> {
        only(v, "config", &["bundles"])?;
        let new = list(v, "bundles")?.iter().map(|b| {
            let name = text(b, "name")?;
            only(b, &name, &["name", "note", "lines", "rule"])?;
            Ok(Bundle { rule: Some(rule(&b["rule"]).map_err(|e| format!("{name}: rule: {e}"))?), ..bundle(b)? })
        }).collect::<Res<Vec<_>>>()?;
        twice(self.bundles.iter().chain(&new).map(|b| &b.name))?;
        let variants = new.iter().map(|b| Variant { name: b.name.clone(), show: vec!["base".into(), b.name.clone()], shuffled: false }).collect();
        Ok(Config { calls_total: self.calls_total, bundles: std::iter::once(self.bundle("base")?.clone()).chain(new).collect(), variants })
    }
    pub fn variant(&self, name: &str) -> Res<&Variant> { self.variants.iter().find(|v| v.name == name).ok_or_else(|| format!("unknown variant {name} — {}", self.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(" · "))) }
    pub fn bundle(&self, name: &str) -> Res<&Bundle> { self.bundles.iter().find(|b| b.name == name).ok_or_else(|| format!("unknown bundle {name}")) }
}
fn bundle(b: &Value) -> Res<Bundle> {
    let name = text(b, "name")?;
    let lines = list(b, "lines")?.iter().map(|l| line(l).map_err(|e| format!("{name}: {e}"))).collect::<Res<Vec<_>>>()?;
    Ok(Bundle { note: text(b, "note")?, lines, name, rule: None })
}
fn rule(r: &Value) -> Res<Rule> {
    only(r, "rule", &["cell", "long", "short"])?;
    let when = |k: &str| {
        let t = text(r, k)?;
        let (op, x) = (t.chars().next().unwrap_or(' '), t.get(1..).unwrap_or("").trim().to_string());
        let ok = match op { '>' | '<' => x.parse::<f64>().is_ok_and(f64::is_finite), '=' => !x.is_empty(), _ => false };
        if ok { Ok((op, x)) } else { Err(format!("{k} must look like \"> 55\" · \"< 45\" · \"= up\" ({t})")) }
    };
    Ok(Rule { cell: text(r, "cell")?, long: when("long")?, short: when("short")? })
}
fn line(l: &Value) -> Res<Line> {
    let calc = text(l, "calc")?;
    only(l, &calc, &["calc", "tf", "period", "show"])?;
    let (_, tfs, n, many) = CALCS.iter().find(|c| c.0 == calc).ok_or_else(|| format!("unknown calculation {calc}"))?;
    let tf = text(l, "tf")?;
    if !tfs.contains(&tf.as_str()) { return Err(format!("{calc}: bars {tf} cannot be used ({})", tfs.join("·"))) }
    let period = list(l, "period")?.iter().map(|x| x.as_f64().filter(|x| *x >= 1.0)).collect::<Option<Vec<_>>>().filter(|p| p.len() == *n).ok_or_else(|| format!("{calc}: the periods are {n} numbers of at least 1"))?;
    let show = l["show"].as_u64().filter(|x| *x == 1 || *many && *x > 1).ok_or_else(|| format!("{calc}: odd number of values to show"))? as usize;
    Ok(Line { calc, tf, period, show })
}
/// Is no field missing and none too many?
fn only(v: &Value, at: &str, keys: &[&str]) -> Res<()> {
    let m = v.as_object().ok_or_else(|| format!("{at}: not a table"))?;
    if let Some(k) = keys.iter().find(|k| !m.contains_key(**k)) { return Err(format!("{at}: no field {k}")) }
    m.keys().find(|k| !keys.contains(&k.as_str())).map_or(Ok(()), |k| Err(format!("{at}: unknown field {k}")))
}
fn text(v: &Value, k: &str) -> Res<String> { v[k].as_str().map(String::from).ok_or_else(|| format!("the field {k} is missing or no text")) }
fn list<'a>(v: &'a Value, k: &str) -> Res<&'a Vec<Value>> { v[k].as_array().filter(|l| !l.is_empty()).ok_or_else(|| format!("the field {k} is missing or an empty list")) }
fn twice<'a>(names: impl Iterator<Item = &'a String>) -> Res<()> { let mut s = std::collections::BTreeSet::new(); for n in names { if !s.insert(n) { return Err(format!("the name is taken {n}")) } } Ok(()) }

/// The registered prompts. guess = 30 guesses (one a day from the selection span).
pub fn jobs(cfg: &Config, raw: &raw::Raw, v: &Variant, cycles: &[i64]) -> Res<Vec<Job>> { cycles.iter().map(|t| Ok(Job::new(&v.name, *t, prompt::prompt(cfg, v, *t, raw)?))).collect() }
pub fn guesses(cfg: &Config, raw: &raw::Raw) -> Res<Vec<Job>> { select().into_iter().step_by(6).map(|t| Ok(Job::new(ask::GUESS, t, prompt::guess(cfg, t, raw)?))).collect() }

/// Calls are counted in one place, whichever working folder runs them — the answers and the call record are in results/ of the main folder.
pub fn main_tree(root: &Path) -> Res<PathBuf> { at_ops::sh_in(root, &["git", "worktree", "list", "--porcelain"])?.lines().find_map(|l| l.strip_prefix("worktree ")).map(PathBuf::from).ok_or_else(|| "main folder not found".into()) }

/// The command `at-lab llm …` (how to use it = main.rs). → (last line, exit code)
pub fn run(mut it: impl Iterator<Item = String>) -> Res<(String, i32)> {
    let what = it.next().unwrap_or_default();
    let mut f: HashMap<String, String> = HashMap::new();
    let (mut dry, mut second) = (false, false);
    while let Some(x) = it.next() {
        match (what.as_str(), x.as_str()) {
            ("ask" | "guess", "--dry") => dry = true,
            ("score", "--confirm") => second = true,
            (_, "--root" | "--data") | ("ask", "--variant" | "--cycle") | ("guess", "--n") | ("check", "--bundle") => { let v = it.next().ok_or_else(|| format!("{x} has no value"))?; f.insert(x, v); }
            _ => return Err(format!("llm {what} does not take {x}")),
        }
    }
    let need = |k: &str| f.get(k).ok_or_else(|| format!("{k} is needed"));
    let root = at_ops::root(f.get("--root"))?;
    let (data, at) = (f.get("--data").map_or(root.join("data"), PathBuf::from), root.join("results/lab/llm/raw"));
    let home = main_tree(&root)?.join("results/lab/llm");
    let dir = home.join("ask");
    let (cfg, load) = (Config::read(&root)?, || raw::Raw::load(&data, &at));
    let list = match what.as_str() {
        "data" => {
            let slow = |u: &str| { std::thread::sleep(std::time::Duration::from_millis(300)); at_jobs::web::get(u) };      // the call limit is shared with the operating bot, which has the same address
            let (gone, files) = raw::fetch(&at, &raw::zip, &slow)?;
            let (raw, mut n) = (load()?, 0);
            for v in &cfg.variants { n += jobs(&cfg, &raw, v, &[select(), confirm()].concat())?.len() }      // does what was fetched meet the needs of its user: every registered prompt is built once
            return Ok((format!("all data fetched → {} · missing lines of open interest {gone} (files {files}) · all {n} questions can be made", at.display()), 0));
        }
        "ask" => {
            let (t, v) = (crate::ledger::cycle_ms(need("--cycle")?)?, need("--variant")?);
            // the confirmation span is asked only after a variant has passed the selection span, and only that variant and base
            if !select().contains(&t) && !(confirm().contains(&t) && score::picked(&home)?.is_some_and(|p| *v == p || v == "base")) { return Err(format!("{} {v}: not a cycle of the selection span (180 of them, every 4 hours from 2026-11-01T00:02:00+00:00), or the confirmation span with a variant that has not passed", crate::ledger::iso_ms(t))) }
            let raw = load()?;
            let who = if v == "all" { cfg.variants.iter().collect() } else { vec![cfg.variant(v)?] };
            who.into_iter().map(|v| jobs(&cfg, &raw, v, &[t])).collect::<Res<Vec<_>>>()?.into_iter().flatten().collect()
        }
        "guess" => {
            let n: usize = need("--n")?.parse().map_err(|_| "--n is not a number")?;
            let mut l = guesses(&cfg, &load()?)?;
            if !(1..=l.len()).contains(&n) { return Err(format!("--n is 1~{}", l.len())) }
            l.truncate(n);
            l
        }
        "check" => {
            let (cfg, raw) = (cfg.trials(&root)?, load()?);
            let names: Vec<&str> = match f.get("--bundle") { Some(n) => vec![cfg.variant(n)?.name.as_str()], None => cfg.variants.iter().map(|v| v.name.as_str()).collect() };
            for n in &names { println!("{}\n", score::check(&cfg, &raw, n)?) }
            return Ok((format!("can be registered {} ({}) — only the shape was looked at, this is no verdict. No model was called", names.len(), names.join(" · ")), 0));
        }
        "score" => {
            let none = |u: &str| Err(format!("no 1-minute bars ({u}) — first at-lab llm data"));
            return score::score(&score::Ask { cfg: &cfg, raw: &load()?, dir: &dir, out: &home, market: &|| raw::minutes(&at, &none) }, second);
        }
        _ => return Err("usage: at-lab llm data|check|ask|guess|score".into()),
    };
    let (left, n, cap) = (ask::todo(&dir, &list)?, ask::used(&dir)?, cfg.calls_total);
    let size = format!("to call {} · question of {} characters · so far {n}/{cap}", left.len(), left.iter().map(|j| j.prompt.chars().count()).sum::<usize>());
    if dry { for j in &left { println!("{} {}: {} characters", j.name, crate::ledger::iso_ms(j.cycle), j.prompt.chars().count()) } return Ok((format!("nothing called — {size}"), 0)) }
    println!("{size}");
    let n = ask::ask(&ask::World { bin: "claude", dir: &dir, cap, model: at_jobs::ledger::judge::MODEL, clock: &|| (at_ops::now_s() * 1000.0) as i64, nap: &|s| std::thread::sleep(std::time::Duration::from_secs_f64(s)) }, &list)?;
    Ok((format!("{n} answers → {}", dir.display()), 0))
}
