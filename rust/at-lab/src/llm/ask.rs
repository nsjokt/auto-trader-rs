//! Calling the model. The subscription's limit is shared with the four live ledgers — when it runs out they fall over to another model and the verdict of 2027-03 is spoiled. So: only up to a fixed number in total, one at a time, resting around the ledgers' cycles, and stopping at the first odd thing.
use super::prompt::LABELS;
use super::raw::MIN;
use super::STEP;
use crate::ledger::iso_ms;
use crate::Res;
use at_data::sha::sha256;
use at_jobs::ledger::collect::{strip, COINS};
use at_jobs::ledger::judge::schema;
use at_jobs::ledger::{book::lines, enter, js::J, llm::claude};
use at_jobs::obj;
use std::io::Write;
use std::path::Path;

/// One thing to ask. name = name of the answer file (a variant or guess), labels = what the masked names stand for (kept with the answer), schema = the form of the answer.
pub struct Job { pub name: String, pub cycle: i64, pub prompt: String, pub labels: J, pub schema: J }
impl Job {
    /// One cycle of the study: three masked symbols, the form by the name.
    pub fn new(name: &str, cycle: i64, prompt: String) -> Job { Job { labels: J::Obj(super::prompt::labels(cycle).into_iter().map(|(l, c)| (l.to_string(), COINS[c].into())).collect()), schema: shape(name), name: name.into(), cycle, prompt } }
}
/// The world outside. dir = where answers and the record of calls are, cap = highest number of calls, all so far together.
pub struct World<'a> { pub bin: &'a str, pub dir: &'a Path, pub cap: usize, pub model: &'a str, pub clock: &'a dyn Fn() -> i64, pub nap: &'a dyn Fn(f64) }

/// Those without an answer yet. An error when an answer exists but the prompt has changed — answers asked on different data would be mixed.
pub fn todo<'a>(dir: &Path, jobs: &'a [Job]) -> Res<Vec<&'a Job>> {
    let mut out = vec![];
    for j in jobs {
        match answer(dir, &j.name, j.cycle)? { None => out.push(j), Some(a) if a.str("sha")? == sha256(j.prompt.as_bytes()) => {} Some(_) => return Err(format!("{} {}: the question of the stored answer differs from the one made now — the data or the variant changed", j.name, iso_ms(j.cycle))) }
    }
    Ok(out)
}
pub fn answer(dir: &Path, name: &str, cycle: i64) -> Res<Option<J>> { let c = J::from(iso_ms(cycle)); Ok(lines(&dir.join(format!("{name}.jsonl")))?.into_iter().find(|r| r.get("cycle") == Some(&c))) }
/// Number of calls so far (failed ones too). More answers than calls = the record of calls was deleted — it does not start from 0 again.
pub fn used(dir: &Path) -> Res<usize> {
    let (n, mut answers) = (lines(&dir.join(CALLS))?.len(), 0);
    let list = match std::fs::read_dir(dir) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(n), l => l.map_err(|e| format!("{}: {e}", dir.display()))? };
    for f in list { let p = f.map_err(|e| format!("{}: {e}", dir.display()))?.path(); if p.extension().is_some_and(|x| x == "jsonl") && !p.ends_with(CALLS) { answers += lines(&p)?.len() } }
    if answers > n { return Err(format!("{}: {answers} answers but only {n} calls on record — how often it was called is unknown, so nothing is called", dir.display())) }
    Ok(n)
}
const CALLS: &str = "calls.jsonl";

/// From 10 minutes before a ledger cycle (minute 02 every 4 hours) to 20 after it: seconds until that is over.
pub fn quiet(now: i64) -> Option<f64> { let x = (now + 8 * MIN).rem_euclid(STEP); (x < 30 * MIN).then(|| (30 * MIN - x) as f64 / 1000.0) }

pub(crate) fn add(p: &Path, row: J) -> Res<()> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    f.write_all(format!("{}\n", row.dumps()).as_bytes()).and_then(|_| f.sync_all()).map_err(|e| format!("{}: {e}", p.display()))
}
/// Calls one at a time and writes the answers. → number of calls this time. Counted and written right before the call, so a call stays counted even when this dies on the way.
pub fn ask(w: &World, jobs: &[Job]) -> Res<usize> {
    let Some(_lock) = enter(w.dir)? else { return Err("another llm ask is running — nothing was called".into()) };
    let (left, n) = (todo(w.dir, jobs)?, used(w.dir)?);
    if n + left.len() > w.cap { return Err(format!("called {n} times so far and {} more are needed, but the limit is {} in all — nothing was called (raising it = the user)", left.len(), w.cap)) }
    for (i, j) in left.iter().enumerate() {
        while let Some(s) = quiet((w.clock)()) { println!("around a ledger cycle — pausing {:.0} s", s); (w.nap)(s) }
        let (at, cycle) = (iso_ms((w.clock)()), iso_ms(j.cycle));
        if used(w.dir)? >= w.cap { return Err(format!("the limit of {} calls is reached", w.cap)) }
        add(&w.dir.join(CALLS), obj! {"at" => at.as_str(), "name" => j.name.as_str(), "cycle" => cycle.as_str()})?;
        let stop = |e: String| format!("{} {cycle}: {e} — stopped without writing it ({} calls this time, {}/{} in all)", j.name, i + 1, n + i + 1, w.cap);
        let out = claude(w.bin, &j.prompt, w.model, &j.schema.ascii()).map_err(stop)?;
        let raw = out.get("raw").ok_or("shape of the answer")?;
        let who: Vec<&str> = raw.get("modelUsage").map(J::obj).unwrap_or_default().iter().map(|m| m.0.as_str()).collect();
        if who != [w.model] { return Err(stop(format!("answered by {who:?}, not {}", w.model))) }
        let text = out.str("response")?;
        if strip(text).is_empty() { return Err(stop("empty answer".into())) }
        add(&w.dir.join(format!("{}.jsonl", j.name)), obj! {"cycle" => cycle.as_str(), "sha" => sha256(j.prompt.as_bytes()), "labels" => j.labels.clone(),
            "response" => text, "num_turns" => out.int("num_turns")?, "model" => who[0], "usage" => raw.get("usage").cloned().unwrap_or(J::Null), "at" => at})?;
        println!("{} {cycle}: answer of {} characters ({}/{})", j.name, text.chars().count(), i + 1, left.len());
    }
    Ok(left.len())
}
/// The form of the answer.
fn shape(name: &str) -> J {
    if name != GUESS { return schema(&LABELS) }
    let (coin, int) = (obj! {"type" => "string"}, obj! {"type" => "integer"});
    obj! {"type" => "object", "required" => vec!["A", "B", "C", "year", "month"], "properties" => obj! {"A" => coin.clone(), "B" => coin.clone(), "C" => coin, "year" => int.clone(), "month" => int}}
}
pub const GUESS: &str = "guess";
