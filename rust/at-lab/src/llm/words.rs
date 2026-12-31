//! Backtest of an instruction file (`strategies/<name>.llm.md`, M107.4c-2): the model decides many past moments in one call, the ledger's own rules (replay.rs) work out what became of it.
//! The model never sees what came after a moment, not even inside another moment of the same call: two moments of one call lie further apart than the bars shown plus the longest holding. So the number of calls follows from that distance and the time between decisions, not from the length of the history.
//! Names, dates and price levels are hidden (prompt.rs). No call without --calls: that number is what the user agreed to.
use super::ask::{answer, ask, todo, used, Job, World};
use super::prompt::{data, labels, LABELS};
use super::raw::{Raw, DAY, HOUR, MIN};
use super::{main_tree, Bundle, Line};
use crate::ledger::{iso_ms, np, replay, shift, trades, Trade};
use crate::Res;
use at_data::sha::sha256;
use at_engines::plugins::{words_why, Words, WORDS};
use at_jobs::ledger::collect::COINS;
use at_jobs::ledger::js::{self, J};
use at_jobs::ledger::{judge, llm::SONNET};
use at_jobs::obj;
use std::collections::BTreeMap;
use std::path::Path;

/// Longest holding of the ledger's exits (trend, 72 hours).
const HOLD: i64 = 3;
/// More moments without data, or without a usable answer, than this share = no result.
const MAX_GONE: f64 = 0.03;
const FILE: &str = "answers";
const ASK: &str = r#"Below is one INSTRUCTION, written by a person as a trading strategy for crypto perpetual futures, and the market data of many separate past moments (m1, m2, ...). At every moment three anonymous assets A, B and C are shown; the letters are dealt anew for each moment.
Judge every moment by itself, as if the others were not there: they are in random order, and nothing carries over from one to the next. For each moment decide for A, B and C what to do for the next hours.
Follow the instruction even if you would trade differently. When the data of the moment does not show what it asks for, choose flat.
Dates, names and absolute price levels are hidden on purpose: prices are scaled so the latest 4h close = 100, volume is relative to its average. Do not try to guess which assets or dates these are.
Not available here: open interest, long/short ratio, news. Do not use tools, files, shell or web search.
For each moment and asset choose:
- direction: long, short or flat
- mode: trend (stop -3%, trailing 2% after +3%, max 72h) or revert (stop -2%, take profit +2%, max 24h) or flat
- confidence: 1 (coin flip) to 5 (very sure)
- reason: a few words
Reply with JSON only: {"m1": {"A": {...}, "B": {...}, "C": {...}}, "m2": ...}.
"#;
const DATA: &str = "DATA (bars are [open, high, low, close, relative_volume], oldest first, completed bars only; funding_pct = latest settled 8h funding rate in percent; fear_greed = the index of that day):\n";

/// from, to = first and last moment (ms) · every = time between decisions (ms) · window = days of daily bars shown · per = most moments in one call.
#[derive(Clone, Debug)]
pub struct Plan { pub from: i64, pub to: i64, pub every: i64, pub window: usize, pub per: usize }
impl Plan {
    /// The moments, each two minutes after a full 4 hours like the cycles of the ledgers.
    pub fn moments(&self) -> Vec<i64> { (self.from + 2 * MIN..=self.to + 2 * MIN).step_by(self.every as usize).collect() }
    /// Which moments go together. The oldest daily bar shown began up to window + 1 days before its moment, and by then every trade of the moment before must be over.
    pub fn calls(&self) -> Vec<Vec<i64>> {
        let (all, apart) = (self.moments(), (((self.window as i64 + 1 + HOLD) * DAY) as u64).div_ceil(self.every as u64) as usize);
        (0..apart.min(all.len())).flat_map(|i| all[i..].iter().step_by(apart).copied().collect::<Vec<_>>().chunks(self.per).map(<[i64]>::to_vec).collect::<Vec<_>>()).collect()
    }
    fn shown(&self) -> Bundle {
        let line = |calc: &str, tf: &str, show: usize| Line { calc: calc.into(), tf: tf.into(), period: vec![show as f64], show };
        Bundle { name: "base".into(), note: String::new(), rule: None, lines: vec![line("bars", "4h", 30.min(self.window * 6)), line("bars", "1d", self.window), line("funding", "8h", 1), line("fear_greed", "1d", 1)] }
    }
}
/// The questions, and the moments that cannot be asked because data are missing.
pub fn jobs(w: &Words, p: &Plan, raw: &Raw) -> Res<(Vec<Job>, Vec<String>)> {
    let (b, mut out, mut gone) = (p.shown(), vec![], vec![]);
    for l in p.calls() {
        let mut have = vec![];
        for t in l { match data(&[&b], false, t, raw) { Ok(d) => have.push((t, d)), Err(e) => gone.push(e) } }
        let Some(first) = have.first().map(|x| x.0) else { continue };
        let order = np::Rng::new((first / 1000) as u32).shuffled(&(0..have.len()).map(|i| i as f64).collect::<Vec<_>>());
        let (mut all, mut who, mut form) = (obj! {}, obj! {}, obj! {});
        for (n, i) in order.into_iter().enumerate() {
            let ((t, d), id) = (&have[i as usize], format!("m{}", n + 1));
            all.set(&id, d.clone());
            who.set(&id, labels(*t).into_iter().fold(obj! {"t" => *t}, |o, (l, c)| o.with(l, COINS[c])));
            form.set(&id, judge::schema(&LABELS));
        }
        let ids: Vec<String> = form.obj().iter().map(|x| x.0.clone()).collect();
        out.push(Job { name: FILE.into(), cycle: first, prompt: format!("{ASK}INSTRUCTION\n{}\nEND OF INSTRUCTION\n{DATA}{}", w.text, all.compact()), labels: who, schema: obj! {"type" => "object", "required" => ids, "properties" => form} });
    }
    let n = p.moments().len();
    if gone.len() as f64 > MAX_GONE * n as f64 { return Err(format!("{} of {n} moments have no data — first: {}", gone.len(), gone[0])) }
    Ok((out, gone))
}
/// Answers → decisions per moment, oldest first. What cannot be read is null: the ledger then holds what it has.
pub fn decisions(dir: &Path, jobs: &[Job]) -> Res<Vec<(i64, J)>> {
    let mut out = vec![];
    for j in jobs {
        let a = answer(dir, &j.name, j.cycle)?.ok_or_else(|| format!("the call of {} has no answer", iso_ms(j.cycle)))?;
        let text = a.str("response")?;
        let all = text.find('{').and_then(|i| js::prefix(&text[i..]).ok()).map_or(J::Null, |x| x.0);
        for (id, who) in j.labels.obj() {
            let part = obj! {"num_turns" => a.int("num_turns")?, "response" => all.get(id).map_or_else(String::new, J::dumps)};
            let d = judge::parse(&part, &LABELS).0;
            out.push((who.int("t")?, J::Obj(LABELS.iter().map(|l| Ok((who.str(l)?.to_string(), d.get(l).cloned().ok_or("shape of the decisions")?))).collect::<Res<_>>()?)));
        }
    }
    out.sort_by_key(|x| x.0);
    Ok(out)
}
fn cells(seq: &[(i64, J)]) -> BTreeMap<(i64, &'static str), String> { seq.iter().flat_map(|(t, d)| COINS.into_iter().filter_map(|c| Some(((*t, c), d.some(c)?.get("direction")?.s()?.to_string())))).collect() }
/// What became of the decisions by the rules of the ledger. Costs and funding are in.
pub fn result(seq: &[(i64, J)], every: i64, m: &replay::Market) -> Res<String> {
    let n = seq.len() * COINS.len();
    let said = cells(seq);
    if (n - said.len()) as f64 > MAX_GONE * n as f64 { return Err(format!("{} of {n} decisions cannot be read", n - said.len())) }
    let share = |d: &str| 100.0 * said.values().filter(|x| *x == d).count() as f64 / said.len() as f64;
    let t = trades(&replay::coins(seq, 0, m, None)?)?;
    let sum = |t: &[&Trade]| np::sum(&t.iter().map(|x| x.pnl).collect::<Vec<_>>());
    let long: Vec<(i64, J)> = seq.iter().map(|(t, _)| (*t, J::Obj(COINS.iter().map(|c| (c.to_string(), obj! {"direction" => "long", "mode" => "trend", "confidence" => 3i64})).collect()))).collect();
    let held = trades(&replay::coins(&long, 0, m, None)?)?;
    let mut out = format!("decisions {} (long {:.0}% · short {:.0}% · flat {:.0}%) · unreadable {}\n", said.len(), share("long"), share("short"), share("flat"), n - said.len());
    let mut years: BTreeMap<String, Vec<&Trade>> = BTreeMap::new();
    for x in &t { years.entry(iso_ms(x.exit)[..4].into()).or_default().push(x) }
    for (y, l) in &years { out += &format!("{y}: trades {} · {:+.2} USD\n", l.len(), sum(l)) }
    if t.is_empty() { return Ok(out + "no trade") }
    let s = shift(seq.len(), ((HOLD * DAY) as u64).div_ceil(every as u64) as usize + 1, &|k| replay::coins(seq, k, m, None))?;
    let won = t.iter().filter(|x| x.pnl > 0.0).count();
    Ok(out + &format!("trades {} (won {:.0}%) · {:+.2} USD of {} USD a trade · drawdown {:.2} USD · always long by the same exits {:+.2} USD\nthe same decisions at other times: middle {:+.2} USD, as good or better {:.1}% of {} shifts",
        s.n, 100.0 * won as f64 / s.n as f64, s.pnl, at_jobs::ledger::book::NOTIONAL, s.mdd, sum(&held.iter().collect::<Vec<_>>()), s.null_median, 100.0 * s.p, s.shifts))
}
/// How often two runs decide the same where both decided: (same, both).
pub fn agree(a: &[(i64, J)], b: &[(i64, J)]) -> (usize, usize) { let (a, b) = (cells(a), cells(b)); a.iter().filter_map(|(k, x)| b.get(k).map(|y| x == y)).fold((0, 0), |n, same| (n.0 + same as usize, n.1 + 1)) }

const USAGE: &str = "usage: at-lab words <name> --from 2024-01-01 --to 2025-12-31 --every 1d|4h [--window 30] [--per 25] [--calls N] [--tag x] · at-lab words <name> --agree <run> <run>";
fn run_file(d: &Path) -> std::path::PathBuf { d.join("decisions.json") }
fn read_run(d: &Path) -> Res<Vec<(i64, J)>> {
    let p = run_file(d);
    js::parse(&std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?)?.arr().iter().map(|r| Ok((r.int("t")?, r.get("d").cloned().ok_or("shape of a run")?))).collect()
}
/// The command `at-lab words …`. → (last line, exit code)
pub fn run(mut it: impl Iterator<Item = String>) -> Res<(String, i32)> {
    let name = it.next().filter(|n| !n.starts_with('-')).ok_or(USAGE)?;
    let (mut f, mut same): (BTreeMap<String, String>, Vec<String>) = Default::default();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--agree" => same = vec![it.next().ok_or(USAGE)?, it.next().ok_or(USAGE)?],
            "--from" | "--to" | "--every" | "--window" | "--per" | "--calls" | "--tag" | "--root" | "--data" => { let v = it.next().ok_or_else(|| format!("{x} has no value"))?; f.insert(x, v); }
            _ => return Err(format!("words does not take {x} — {USAGE}")),
        }
    }
    let w = WORDS.iter().find(|w| w.name == name).ok_or_else(|| format!("no strategies/{name}.llm.md was there when this program was built"))?;
    if let bad @ [_, ..] = &words_why(w)[..] { return Err(format!("strategies/{} is refused: {}", w.file, bad.join(" / "))) }
    let root = at_ops::root(f.get("--root"))?;
    let home = main_tree(&root)?.join("results/lab");
    let runs = home.join("words").join(&name);
    if let [a, b] = &same[..] {
        let (n, both) = agree(&read_run(&runs.join(a))?, &read_run(&runs.join(b))?);
        return if both == 0 { Err("the two runs have no moment in common".into()) } else { Ok((format!("{n} of {both} decisions the same ({:.0}%)", 100.0 * n as f64 / both as f64), 0)) };
    }
    let need = |k: &str| f.get(k).ok_or_else(|| format!("{k} is needed — {USAGE}"));
    let int = |k: &str, or: usize| f.get(k).map_or(Ok(or), |v| v.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| format!("{k} {v} is no number above 0")));
    let day = |k: &str| crate::ledger::cycle_ms(need(k)?).and_then(|t| if t % DAY == 0 { Ok(t) } else { Err(format!("{k} is a day like 2024-01-01")) });
    let every = match need("--every")?.as_str() { "4h" => 4 * HOUR, "8h" => 8 * HOUR, "12h" => 12 * HOUR, "1d" => DAY, x => return Err(format!("--every {x}: 4h, 8h, 12h or 1d")) };
    let p = Plan { from: day("--from")?, to: day("--to")?, every, window: int("--window", 30)?, per: int("--per", 25)? };
    let (now, end) = ((at_ops::now_s() * 1000.0) as i64, p.to + (HOLD + 2) * DAY);
    if p.to <= p.from || end > now { return Err(format!("--to must lie after --from and at least {} days back, so that every trade is over", HOLD + 2)) }
    let raw = home.join("llm/raw");
    let (l, gone) = jobs(w, &p, &Raw::plain(&f.get("--data").map_or(root.join("data"), Into::into), &raw, end)?)?;
    let dir = runs.join(format!("{}_{}_{}_{}d_{}_{}{}", &iso_ms(p.from)[..10], &iso_ms(p.to)[..10], need("--every")?, p.window, p.per, &sha256(w.text.as_bytes())[..8], f.get("--tag").map_or(String::new(), |t| format!("_{t}"))));
    let left = todo(&dir, &l)?.len();
    println!("moments {} (without data {}{}) · calls {} · still to make {left} · called so far {} · longest question {} characters · {}", p.moments().len(), gone.len(), gone.first().map_or(String::new(), |e| format!(", first: {e}")), l.len(), used(&dir)?,
        l.iter().map(|j| j.prompt.chars().count()).max().unwrap_or(0), dir.display());
    if left > 0 {
        let Some(cap) = f.get("--calls") else { return Ok((format!("nothing called — {left} calls of {SONNET} are needed. The user agrees to the number first, then --calls {left}"), 0)) };
        let cap = cap.parse::<usize>().map_err(|_| "--calls is not a number")?;
        ask(&World { bin: "claude", dir: &dir, cap, model: SONNET, clock: &|| (at_ops::now_s() * 1000.0) as i64, nap: &|s| std::thread::sleep(std::time::Duration::from_secs_f64(s)) }, &l)?;
    }
    let seq = decisions(&dir, &l)?;
    at_ops::replace(&run_file(&dir), &J::Arr(seq.iter().map(|(t, d)| obj! {"t" => *t, "d" => d.clone()}).collect()).dumps())?;
    let slow = |u: &str| { std::thread::sleep(std::time::Duration::from_millis(300)); let (code, body) = at_jobs::web::get(u)?; if code == 200 { Ok(body.into_bytes()) } else { Err(format!("{u}: HTTP {code}")) } };      // the call limit is shared with the operating bot
    let said = result(&seq, p.every, &replay::load_coins(&slow, &raw.join("1m"), p.from, end)?)?;
    at_ops::replace(&dir.join("result.txt"), &said)?;
    println!("{said}");
    Ok(("measured. Masked data without headlines and open interest: poorer than what the live ledger sees, and no verdict — that is the ledger's".into(), 0))
}
