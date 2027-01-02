//! What was tried and what was looked at, for every idea — so that trying often and looking twice cannot make luck look like skill.
//! Two rules: (1) the last year is kept from every measurement of a candidate; the judgement opens it once, when everything else has passed. (2) the more was tried for the idea so far, the more a result must show (the checks "better than luck" and "placebo"), not only for the parameter sets of today.
//! One book for all working copies (results/lab/trials.jsonl of the main folder). It begins on 2026-12-31: what was tried before is not in it.
use crate::candidates::{Candidate, Set};
use crate::data::{Bars, Sym};
use crate::ledger::iso_ms;
use crate::sim::simulate;
use crate::Res;
use at_data::sha::sha256;
use at_jobs::ledger::book::lines;
use at_jobs::ledger::js::J;
use at_jobs::obj;
use std::collections::BTreeSet;
use std::path::PathBuf;

const DAY: f64 = 86400.0;
/// How much of the end is kept closed.
pub const LOCK: f64 = 365.0 * DAY;
/// Fewer trades than this in the closed year say nothing; then it stays closed.
pub(crate) const FEW: usize = 5;

/// Measurements of a candidate end here (midnight).
pub fn cut(now: f64) -> f64 { ((now - LOCK) / DAY).floor() * DAY }
fn day(t: f64) -> String { iso_ms((t * 1000.0) as i64)[..10].into() }
/// dip, dip2, dip_2 and dip_v2 are one idea. shortcut: a new version under another name is a new idea to this book; the skill strategy-validation says how to name it.
pub fn idea(id: &str) -> &str {
    let x = id.trim_end_matches(|c: char| c.is_ascii_digit());
    let x = if x.len() == id.len() { id } else { x.strip_suffix("_v").or(x.strip_suffix('_')).unwrap_or(x) };
    if x.is_empty() { id } else { x }
}
/// Made-up bars, always the same: what a signal does on them tells whether its rules changed (moving code about or a new bar in the data does not).
fn probe(tf: f64) -> Bars {
    let (mut b, mut z, mut p) = (Bars { tf, tick: 0.01, ..Default::default() }, 7u64, 100.0f64);
    let mut dice = || { z = z.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E_F767_814F); (z >> 33) as f64 / (1u64 << 31) as f64 - 0.5 };
    for i in 0..3000 {
        let (o, jump, wave) = (p, if i % 97 == 0 { 0.12 } else { 0.03 }, 0.004 * (i as f64 / 60.0).sin());
        p = (o * (1.0 + wave + jump * dice())).max(1.0);
        b.push(1_577_836_800.0 + i as f64 * tf, [o, o.max(p) * (1.0 + 0.02 * (dice() + 0.5)), o.min(p) * (1.0 - 0.02 * (dice() + 0.5)), p, 1000.0 * (1.0 + dice()) * if i % 41 == 0 { 6.0 } else { 1.0 }]);
        b.rate.push(0.0004 * dice());
    }
    b
}
/// One thing tried: these rules on these symbols at this interval. The exchange is not part of it (another exchange is a check, not a try).
pub fn key(c: &Candidate, set: &Set, market: &str, target: &str, tf: &str) -> Res<String> {
    let g = (c.signal)(&probe(crate::data::secs(tf)?), &set.p);
    let fills: Vec<_> = g.fills.iter().flatten().map(|f| (f.side, f.entry.0, f.exit.map(|x| x.0))).collect();
    let mut coins: Vec<&str> = target.split('+').collect();
    coins.sort_unstable();
    // a rule that never acts on the made-up bars is told apart by its file, if it has one
    let file = if fills.is_empty() && g.dir.iter().all(|d| *d == 0) { crate::plugins::mark(c.id, "") } else { String::new() };
    let more = if g.exit_short.is_empty() && g.line.is_empty() { String::new() } else { format!(" {:?} {:?}", g.exit_short, g.line) };      // only when there is one: the keys written before stay as they are
    Ok(sha256(format!("{:?} {:?}{more} {fills:?} {file} {:?} {:?} {market} {coins:?} {tf}", g.dir, g.exit, set.p, set.rules).as_bytes())[..16].into())
}

/// web = the folder the screen reads verdicts from (reports/judge of the main folder; the web server sees reports/ but not results/).
pub struct Book { pub file: PathBuf, pub web: PathBuf }
/// The closed year, opened.
#[derive(Clone, Debug, PartialEq)]
pub struct Opened { pub key: String, pub to: f64, pub said: String, pub ok: bool, /** (sum of the returns in %, how sure the year earned) — none in rows from before 2027-01-02 */ pub got: Option<(f64, f64)> }
/// Did the closed year hold up? need = how sure it must be that it earned (0 = the sum is enough).
pub fn held(gain: f64, sure: Option<f64>, need: f64) -> bool { gain > 0.0 && (need == 0.0 || sure.is_some_and(|x| x >= need)) }
impl Book {
    fn rows(&self, idea: &str) -> Res<Vec<J>> { Ok(lines(&self.file)?.into_iter().filter(|r| r.get("idea").and_then(J::s) == Some(idea)).collect()) }
    fn add(&self, row: J) -> Res<()> {
        if let Some(d) = self.file.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))? }
        crate::llm::ask::add(&self.file, row)
    }
    /// Writes down what is about to be shown → number of different things tried for this idea so far.
    pub fn tried(&self, id: &str, l: &[(String, String)], now: f64) -> Res<usize> {
        let mut have: BTreeSet<String> = self.rows(idea(id))?.iter().map(|r| r.str("key").map(String::from)).collect::<Res<_>>()?;
        for (k, what) in l { if have.insert(k.clone()) { self.add(obj! {"idea" => idea(id), "id" => id, "key" => k.as_str(), "what" => what.as_str(), "at" => iso_ms((now * 1000.0) as i64)})? } }
        Ok(have.len())
    }
    pub fn opened(&self, id: &str) -> Res<Vec<Opened>> {
        self.rows(idea(id))?.iter().filter(|r| r.get("opened").is_some()).map(|r| Ok(Opened { key: r.str("key")?.into(), to: r.num("opened")?, said: r.str("said")?.into(), ok: r.get("ok") == Some(&true.into()), got: if r.get("sure").is_some() { Some((r.num("gain")?, r.num("sure")?)) } else { None } })).collect()
    }
    /// The last check: the year nobody has seen. sound = everything else passed, usual = by the set of checks in use (no other may open it). need = how sure it must be that the year earned. play = from when → trades, sum of their returns, how sure. → (what it says, passed; None = stays closed or says nothing)
    pub fn last_year(&self, id: &str, key: &str, now: f64, (sound, usual): (bool, bool), need: f64, play: &dyn Fn(f64) -> Res<(usize, f64, Option<f64>)>) -> Res<(String, Option<bool>)> {
        let old = self.opened(id)?;
        if let Some(o) = old.iter().find(|o| o.key == key) {
            let ok = match o.got { Some((gain, sure)) => Some(held(gain, Some(sure), need)), None if need == 0.0 => Some(o.ok), None => None };
            return Ok((format!("{} (opened on {}, not measured again)", o.said, day(o.to)) + if ok.is_none() { " · how sure it is was not written down then" } else { "" }, ok))
        }
        if !sound { return Ok(("stays closed: it is opened only when everything else has passed".into(), None)) }
        if !usual { return Ok(("stays closed: only the set of checks in use opens it".into(), None)) }
        let from = old.iter().map(|o| o.to).fold(cut(now), f64::max);
        if now - from < LOCK { return Ok((format!("already opened for other rules of this idea on {} — a new year is full on {}", day(from), day(from + LOCK)), None)) }
        let (n, sum, sure) = play(from)?;
        if n < FEW { return Ok((format!("stays closed: {n} trades since {}, at least {FEW} are needed", day(from)), None)) }
        let Some(sure) = sure else { return Ok(("stays closed: how sure it is cannot be told from these days".into(), None)) };
        let (said, ok) = (format!("{sum:+.1}% ({n} trades since {}), {:.1}% sure", day(from), (sure * 1000.0).floor() / 10.0), held(sum, Some(sure), need));
        self.add(obj! {"idea" => idea(id), "id" => id, "key" => key, "opened" => now, "said" => said.as_str(), "ok" => ok, "gain" => sum, "sure" => sure, "at" => iso_ms((now * 1000.0) as i64)})?;      // written before it is shown
        Ok((said, Some(ok)))
    }
}
/// Trades entered from `from` on, starting without a holding: (how many, sum of their returns in %).
pub fn since(c: &Candidate, set: &Set, syms: &[(String, Sym)], cost: f64, from: f64) -> Res<(usize, f64)> {
    let mut out = (0, 0.0);
    for (b, s) in syms { for t in simulate(s, &(c.signal)(&s.sig, &set.p), &set.rules, cost, 0, from).map_err(|e| format!("{b}: {e}"))?.trades { out = (out.0 + 1, out.1 + 100.0 * t.ret) } }
    Ok(out)
}
