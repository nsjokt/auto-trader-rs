//! 모델 부르기. 구독 한도를 도는 장부 넷과 함께 쓴다 — 한도가 차면 그쪽이 다른 모델로 넘어가 2027-03 판정이 더러워진다. 그래서 통틀어 정해진 수까지만, 하나씩, 장부 회차 앞뒤는 쉬고, 하나라도 이상하면 멈춘다.
use super::prompt::LABELS;
use super::raw::MIN;
use super::STEP;
use crate::ledger::iso_ms;
use crate::Res;
use at_data::sha::sha256;
use at_jobs::ledger::collect::{strip, COINS};
use at_jobs::ledger::judge::{schema, MODEL};
use at_jobs::ledger::{book::lines, enter, js::J, llm::claude};
use at_jobs::obj;
use std::io::Write;
use std::path::Path;

/// 부를 것 하나. name = 답 파일의 이름(변형 또는 guess).
pub struct Job { pub name: String, pub cycle: i64, pub prompt: String }
/// 바깥 세상. dir = 답과 부름 기록의 자리, cap = 지금까지 모두 합친 부름의 상한.
pub struct World<'a> { pub bin: &'a str, pub dir: &'a Path, pub cap: usize, pub clock: &'a dyn Fn() -> i64, pub nap: &'a dyn Fn(f64) }

/// 아직 답이 없는 것. 답이 있는데 물음 글이 달라졌으면 오류 — 다른 자료로 물은 답이 섞인다.
pub fn todo<'a>(dir: &Path, jobs: &'a [Job]) -> Res<Vec<&'a Job>> {
    let mut out = vec![];
    for j in jobs {
        match answer(dir, &j.name, j.cycle)? { None => out.push(j), Some(a) if a.str("sha")? == sha256(j.prompt.as_bytes()) => {} Some(_) => return Err(format!("{} {}: the question of the stored answer differs from the one made now — the data or the variant changed", j.name, iso_ms(j.cycle))) }
    }
    Ok(out)
}
pub fn answer(dir: &Path, name: &str, cycle: i64) -> Res<Option<J>> { let c = J::from(iso_ms(cycle)); Ok(lines(&dir.join(format!("{name}.jsonl")))?.into_iter().find(|r| r.get("cycle") == Some(&c))) }
/// 지금까지 부른 수(실패한 것도). 답이 부름보다 많으면 부름 기록이 지워진 것 — 0 부터 다시 세지 않는다.
pub fn used(dir: &Path) -> Res<usize> {
    let (n, mut answers) = (lines(&dir.join(CALLS))?.len(), 0);
    let list = match std::fs::read_dir(dir) { Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(n), l => l.map_err(|e| format!("{}: {e}", dir.display()))? };
    for f in list { let p = f.map_err(|e| format!("{}: {e}", dir.display()))?.path(); if p.extension().is_some_and(|x| x == "jsonl") && !p.ends_with(CALLS) { answers += lines(&p)?.len() } }
    if answers > n { return Err(format!("{}: {answers} answers but only {n} calls on record — how often it was called is unknown, so nothing is called", dir.display())) }
    Ok(n)
}
const CALLS: &str = "calls.jsonl";

/// 장부 회차(4시간마다 02분) 앞 10분 ~ 뒤 20분이면 끝날 때까지의 초.
pub fn quiet(now: i64) -> Option<f64> { let x = (now + 8 * MIN).rem_euclid(STEP); (x < 30 * MIN).then(|| (30 * MIN - x) as f64 / 1000.0) }

fn add(p: &Path, row: J) -> Res<()> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p).map_err(|e| format!("{}: {e}", p.display()))?;
    f.write_all(format!("{}\n", row.dumps()).as_bytes()).and_then(|_| f.sync_all()).map_err(|e| format!("{}: {e}", p.display()))
}
/// 하나씩 부르고 답을 적는다. → 이번에 부른 수. 부르기 바로 앞에 세고 먼저 적으므로, 도중에 죽어도 그 부름은 센 것으로 남는다.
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
        let out = claude(w.bin, &j.prompt, MODEL, &shape(&j.name).ascii()).map_err(stop)?;
        let raw = out.get("raw").ok_or("shape of the answer")?;
        let who: Vec<&str> = raw.get("modelUsage").map(J::obj).unwrap_or_default().iter().map(|m| m.0.as_str()).collect();
        if who != [MODEL] { return Err(stop(format!("answered by {who:?}, not {MODEL}"))) }
        let text = out.str("response")?;
        if strip(text).is_empty() { return Err(stop("empty answer".into())) }
        add(&w.dir.join(format!("{}.jsonl", j.name)), obj! {"cycle" => cycle.as_str(), "sha" => sha256(j.prompt.as_bytes()), "labels" => J::Obj(super::prompt::labels(j.cycle).into_iter().map(|(l, c)| (l.to_string(), COINS[c].into())).collect()),
            "response" => text, "num_turns" => out.int("num_turns")?, "model" => who[0], "usage" => raw.get("usage").cloned().unwrap_or(J::Null), "at" => at})?;
        println!("{} {cycle}: answer of {} characters ({}/{})", j.name, text.chars().count(), i + 1, left.len());
    }
    Ok(left.len())
}
/// 답의 모양.
fn shape(name: &str) -> J {
    if name != GUESS { return schema(&LABELS) }
    let (coin, int) = (obj! {"type" => "string"}, obj! {"type" => "integer"});
    obj! {"type" => "object", "required" => vec!["A", "B", "C", "year", "month"], "properties" => obj! {"A" => coin.clone(), "B" => coin.clone(), "C" => coin, "year" => int.clone(), "month" => int}}
}
pub const GUESS: &str = "guess";
