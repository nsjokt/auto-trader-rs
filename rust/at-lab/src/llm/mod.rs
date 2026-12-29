//! LLM 매매 연구(M105) — "무엇을 더 보여 주면 판단이 나아지나". 등록 문서 = docs/2026-12-28-m105-llm-rnd-design.md. 도는 장부 넷과 따로다: 그 코드·물음 글·손익을 건드리지 않는다.
pub mod ask;
pub mod prompt;
pub mod raw;
pub mod score;

use crate::Res;
use ask::Job;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// 등록된 회차(ms): 고르는 구간 2026-11-01 00:02 부터 180개, 확인 구간 12-01 00:02 부터 156개. 4시간마다.
pub fn select() -> Vec<i64> { (0..180).map(|k| 1_793_491_320_000 + k * STEP).collect() }
pub fn confirm() -> Vec<i64> { (0..156).map(|k| 1_796_083_320_000 + k * STEP).collect() }
const STEP: i64 = 4 * raw::HOUR;

/// 계산 하나가 받는 것: 이름 · 쓸 수 있는 봉 · 기간의 개수 · 여러 개를 보여 줄 수 있나.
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
/// 시험 묶음의 단순 규칙: 칸 하나(목록이면 마지막 값, a.b = 안쪽 칸)가 long 이면 롱, short 면 숏, 둘 다 아니면 쉼.
#[derive(Clone, Debug)]
pub struct Rule { pub cell: String, pub long: (char, String), pub short: (char, String) }
/// shuffled = base 뺀 묶음을 다른 회차의 값으로(뜻 없는 값도 '도움'으로 나오면 재는 법이 틀린 것).
#[derive(Clone, Debug)]
pub struct Variant { pub name: String, pub show: Vec<String>, pub shuffled: bool }
#[derive(Clone, Debug)]
pub struct Config { pub calls_total: usize, pub bundles: Vec<Bundle>, pub variants: Vec<Variant> }

impl Config {
    pub fn read(root: &Path) -> Res<Config> { let p = root.join("config/llm_variants.yaml"); Config::parse(&at_runtime::yaml::read(&p)?).map_err(|e| format!("{}: {e}", p.display())) }
    pub fn parse(v: &Value) -> Res<Config> {
        only(v, "설정", &["calls_total", "bundles", "variants"])?;
        let bundles = list(v, "bundles")?.iter().map(|b| {
            only(b, b["name"].as_str().unwrap_or("이름 없는 묶음"), &["name", "note", "lines"])?;
            bundle(b)
        }).collect::<Res<Vec<_>>>()?;
        let variants = list(v, "variants")?.iter().map(|x| {
            let name = text(x, "name")?;
            only(x, &name, &["name", "show", "shuffled"])?;
            let show = at_ops::names(&x["show"], &name)?;
            if let Some(b) = show.iter().find(|s| !bundles.iter().any(|b| b.name == **s)) { return Err(format!("{name}: 모르는 묶음 {b}")) }
            Ok(Variant { show, shuffled: x["shuffled"].as_bool().ok_or_else(|| format!("{name}: shuffled 가 참·거짓이 아님"))?, name })
        }).collect::<Res<Vec<_>>>()?;
        twice(bundles.iter().map(|b| &b.name))?;
        twice(variants.iter().map(|x| &x.name))?;
        for x in &variants { twice(x.show.iter())? }
        Ok(Config { calls_total: v["calls_total"].as_u64().ok_or("calls_total 이 수가 아님")? as usize, bundles, variants })
    }
    /// 시험 묶음(config/llm_trials.yaml) = 고정된 base + 묶음 하나씩. 고정된 비교(llm_variants.yaml)에는 들어가지 않는다.
    pub fn trials(&self, root: &Path) -> Res<Config> { let p = root.join("config/llm_trials.yaml"); self.with_trials(&at_runtime::yaml::read(&p)?).map_err(|e| format!("{}: {e}", p.display())) }
    pub fn with_trials(&self, v: &Value) -> Res<Config> {
        only(v, "설정", &["bundles"])?;
        let new = list(v, "bundles")?.iter().map(|b| {
            let name = text(b, "name")?;
            only(b, &name, &["name", "note", "lines", "rule"])?;
            Ok(Bundle { rule: Some(rule(&b["rule"]).map_err(|e| format!("{name}: rule: {e}"))?), ..bundle(b)? })
        }).collect::<Res<Vec<_>>>()?;
        twice(self.bundles.iter().chain(&new).map(|b| &b.name))?;
        let variants = new.iter().map(|b| Variant { name: b.name.clone(), show: vec!["base".into(), b.name.clone()], shuffled: false }).collect();
        Ok(Config { calls_total: self.calls_total, bundles: std::iter::once(self.bundle("base")?.clone()).chain(new).collect(), variants })
    }
    pub fn variant(&self, name: &str) -> Res<&Variant> { self.variants.iter().find(|v| v.name == name).ok_or_else(|| format!("모르는 변형 {name} — {}", self.variants.iter().map(|v| v.name.as_str()).collect::<Vec<_>>().join(" · "))) }
    pub fn bundle(&self, name: &str) -> Res<&Bundle> { self.bundles.iter().find(|b| b.name == name).ok_or_else(|| format!("모르는 묶음 {name}")) }
}
fn bundle(b: &Value) -> Res<Bundle> {
    let name = text(b, "name")?;
    let lines = list(b, "lines")?.iter().map(|l| line(l).map_err(|e| format!("{name}: {e}"))).collect::<Res<Vec<_>>>()?;
    Ok(Bundle { note: text(b, "note")?, lines, name, rule: None })
}
fn rule(r: &Value) -> Res<Rule> {
    only(r, "규칙", &["cell", "long", "short"])?;
    let when = |k: &str| {
        let t = text(r, k)?;
        let (op, x) = (t.chars().next().unwrap_or(' '), t.get(1..).unwrap_or("").trim().to_string());
        let ok = match op { '>' | '<' => x.parse::<f64>().is_ok_and(f64::is_finite), '=' => !x.is_empty(), _ => false };
        if ok { Ok((op, x)) } else { Err(format!("{k} 는 \"> 55\" · \"< 45\" · \"= up\" 꼴이어야 함({t})")) }
    };
    Ok(Rule { cell: text(r, "cell")?, long: when("long")?, short: when("short")? })
}
fn line(l: &Value) -> Res<Line> {
    let calc = text(l, "calc")?;
    only(l, &calc, &["calc", "tf", "period", "show"])?;
    let (_, tfs, n, many) = CALCS.iter().find(|c| c.0 == calc).ok_or_else(|| format!("모르는 계산 {calc}"))?;
    let tf = text(l, "tf")?;
    if !tfs.contains(&tf.as_str()) { return Err(format!("{calc}: 봉 {tf} 는 못 쓴다({})", tfs.join("·"))) }
    let period = list(l, "period")?.iter().map(|x| x.as_f64().filter(|x| *x >= 1.0)).collect::<Option<Vec<_>>>().filter(|p| p.len() == *n).ok_or_else(|| format!("{calc}: 기간은 1 이상의 수 {n}개"))?;
    let show = l["show"].as_u64().filter(|x| *x == 1 || *many && *x > 1).ok_or_else(|| format!("{calc}: 보여 줄 개수가 이상함"))? as usize;
    Ok(Line { calc, tf, period, show })
}
/// 칸이 빠지지도 남지도 않았나.
fn only(v: &Value, at: &str, keys: &[&str]) -> Res<()> {
    let m = v.as_object().ok_or_else(|| format!("{at}: 표가 아님"))?;
    if let Some(k) = keys.iter().find(|k| !m.contains_key(**k)) { return Err(format!("{at}: {k} 칸이 없음")) }
    m.keys().find(|k| !keys.contains(&k.as_str())).map_or(Ok(()), |k| Err(format!("{at}: 모르는 칸 {k}")))
}
fn text(v: &Value, k: &str) -> Res<String> { v[k].as_str().map(String::from).ok_or_else(|| format!("{k} 칸이 없거나 글자가 아님")) }
fn list<'a>(v: &'a Value, k: &str) -> Res<&'a Vec<Value>> { v[k].as_array().filter(|l| !l.is_empty()).ok_or_else(|| format!("{k} 칸이 없거나 빈 목록")) }
fn twice<'a>(names: impl Iterator<Item = &'a String>) -> Res<()> { let mut s = std::collections::BTreeSet::new(); for n in names { if !s.insert(n) { return Err(format!("이름이 겹침 {n}")) } } Ok(()) }

/// 등록된 물음 글. guess = 맞히기 30개(고르는 구간에서 하루 하나씩).
pub fn jobs(cfg: &Config, raw: &raw::Raw, v: &Variant, cycles: &[i64]) -> Res<Vec<Job>> { cycles.iter().map(|t| Ok(Job { name: v.name.clone(), cycle: *t, prompt: prompt::prompt(cfg, v, *t, raw)? })).collect() }
pub fn guesses(cfg: &Config, raw: &raw::Raw) -> Res<Vec<Job>> { select().into_iter().step_by(6).map(|t| Ok(Job { name: ask::GUESS.into(), cycle: t, prompt: prompt::guess(cfg, t, raw)? })).collect() }

/// 부른 수는 어느 작업 폴더에서 돌려도 한 자리에서 센다 — 답과 부름 기록은 본 폴더의 results/ 에.
pub fn main_tree(root: &Path) -> Res<PathBuf> { at_ops::sh_in(root, &["git", "worktree", "list", "--porcelain"])?.lines().find_map(|l| l.strip_prefix("worktree ")).map(PathBuf::from).ok_or_else(|| "본 폴더를 못 찾음".into()) }

/// 명령 `at-lab llm …`(쓰는 법 = main.rs). → (마지막 줄, 종료 코드)
pub fn run(mut it: impl Iterator<Item = String>) -> Res<(String, i32)> {
    let what = it.next().unwrap_or_default();
    let mut f: HashMap<String, String> = HashMap::new();
    let (mut dry, mut second) = (false, false);
    while let Some(x) = it.next() {
        match (what.as_str(), x.as_str()) {
            ("ask" | "guess", "--dry") => dry = true,
            ("score", "--confirm") => second = true,
            (_, "--root" | "--data") | ("ask", "--variant" | "--cycle") | ("guess", "--n") | ("check", "--bundle") => { let v = it.next().ok_or_else(|| format!("{x} 값 없음"))?; f.insert(x, v); }
            _ => return Err(format!("llm {what} 에는 {x} 를 쓰지 않는다")),
        }
    }
    let need = |k: &str| f.get(k).ok_or_else(|| format!("{k} 가 필요함"));
    let root = at_ops::root(f.get("--root"))?;
    let (data, at) = (f.get("--data").map_or(root.join("data"), PathBuf::from), root.join("results/lab/llm/raw"));
    let home = main_tree(&root)?.join("results/lab/llm");
    let dir = home.join("ask");
    let (cfg, load) = (Config::read(&root)?, || raw::Raw::load(&data, &at));
    let list = match what.as_str() {
        "data" => {
            let slow = |u: &str| { std::thread::sleep(std::time::Duration::from_millis(300)); at_jobs::web::get(u) };      // 운영 봇과 같은 주소의 호출 한도를 나눠 쓴다
            let (gone, files) = raw::fetch(&at, &raw::zip, &slow)?;
            let (raw, mut n) = (load()?, 0);
            for v in &cfg.variants { n += jobs(&cfg, &raw, v, &[select(), confirm()].concat())?.len() }      // 받은 것이 쓰는 쪽의 조건을 채우는지: 등록된 물음 글을 모두 만들어 본다
            return Ok((format!("자료 다 받음 → {} · 미결제약정의 빠진 줄 {gone}개(파일 {files}개) · 물음 글 {n}개가 모두 만들어짐", at.display()), 0));
        }
        "ask" => {
            let (t, v) = (crate::ledger::cycle_ms(need("--cycle")?)?, need("--variant")?);
            // 확인 구간은 고르는 구간을 통과한 변형이 나온 뒤에, 그것과 base 만 묻는다
            if !select().contains(&t) && !(confirm().contains(&t) && score::picked(&home)?.is_some_and(|p| *v == p || v == "base")) { return Err(format!("{} {v}: 고르는 구간(2026-11-01T00:02:00+00:00 부터 4시간마다 180개)의 회차가 아니거나, 확인 구간인데 통과한 변형이 아님", crate::ledger::iso_ms(t))) }
            let raw = load()?;
            let who = if v == "all" { cfg.variants.iter().collect() } else { vec![cfg.variant(v)?] };
            who.into_iter().map(|v| jobs(&cfg, &raw, v, &[t])).collect::<Res<Vec<_>>>()?.into_iter().flatten().collect()
        }
        "guess" => {
            let n: usize = need("--n")?.parse().map_err(|_| "--n 이 수가 아님")?;
            let mut l = guesses(&cfg, &load()?)?;
            if !(1..=l.len()).contains(&n) { return Err(format!("--n 은 1~{}", l.len())) }
            l.truncate(n);
            l
        }
        "check" => {
            let (cfg, raw) = (cfg.trials(&root)?, load()?);
            let names: Vec<&str> = match f.get("--bundle") { Some(n) => vec![cfg.variant(n)?.name.as_str()], None => cfg.variants.iter().map(|v| v.name.as_str()).collect() };
            for n in &names { println!("{}\n", score::check(&cfg, &raw, n)?) }
            return Ok((format!("등록할 수 있음 {}개({}) — 모양을 본 것이지 합격이 아니다. 모델은 부르지 않았다", names.len(), names.join(" · ")), 0));
        }
        "score" => {
            let none = |u: &str| Err(format!("1분봉이 없음({u}) — 먼저 at-lab llm data"));
            return score::score(&score::Ask { cfg: &cfg, raw: &load()?, dir: &dir, out: &home, market: &|| raw::minutes(&at, &none) }, second);
        }
        _ => return Err("쓰는 법: at-lab llm data|check|ask|guess|score".into()),
    };
    let (left, n, cap) = (ask::todo(&dir, &list)?, ask::used(&dir)?, cfg.calls_total);
    let size = format!("부를 것 {}번 · 물음 글 {}자 · 지금까지 {n}/{cap}번", left.len(), left.iter().map(|j| j.prompt.chars().count()).sum::<usize>());
    if dry { for j in &left { println!("{} {}: {}자", j.name, crate::ledger::iso_ms(j.cycle), j.prompt.chars().count()) } return Ok((format!("부르지 않음 — {size}"), 0)) }
    println!("{size}");
    let n = ask::ask(&ask::World { bin: "claude", dir: &dir, cap, clock: &|| (at_ops::now_s() * 1000.0) as i64, nap: &|s| std::thread::sleep(std::time::Duration::from_secs_f64(s)) }, &list)?;
    Ok((format!("답 {n}개 → {}", dir.display()), 0))
}
