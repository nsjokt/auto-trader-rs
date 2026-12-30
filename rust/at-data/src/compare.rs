//! The close of each finished session against the market's second source, once (M108.5). It changes no bar and holds none back: the outcome is shown in /status, a difference is told once and a person decides (docs/DEVELOPMENT.md, "A close that differs from the second source").
//! Kept in <store>/second_source.json, so that a restart neither asks nor tells again.
use crate::calendar::{iso, Calendar};
use at_runtime::data::Res;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// Sessions kept per symbol. After a longer stop the older ones are not looked at.
const KEEP: usize = 10;
/// Minutes until a session without an answer is asked again, and how often it is asked at all.
const AGAIN_MIN: [i64; 4] = [10, 40, 160, 640];
/// This many sessions in a row without a comparison: the check itself is dead.
pub const DEAD: usize = 5;
/// Closes this far apart are in different units (a split only one side knows), not a wrong price: a day's move taken for another stays below it (1 / 0.7).
const OTHER_UNIT: f64 = 1.45;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome { Equal, Different, NotCompared }
const NAMES: [(Outcome, &str); 3] = [(Outcome::Equal, "equal"), (Outcome::Different, "different"), (Outcome::NotCompared, "not compared")];

/// One session. ours = the stored close as traded that day, or the corrected one. why = why it is not compared. next = when to ask, None = over. no_trade = nobody traded that day by our bar, so a missing price says nothing about the check. told = its alert is out.
#[derive(Clone, Debug, PartialEq)]
pub struct Check { pub out: Outcome, pub ours: Option<f64>, pub theirs: Option<f64>, pub why: String, pub asked: usize, pub next: Option<i64>, pub no_trade: bool, pub told: bool }
/// By day.
pub type Checks = BTreeMap<i64, Check>;

impl Check {
    /// stored = (close, volume) of the stored bar.
    fn new(stored: Option<(f64, f64)>) -> Self {
        let why = if stored.is_some() { "not asked yet" } else { "no saved bar" };
        Check { out: Outcome::NotCompared, ours: stored.map(|x| x.0), theirs: None, why: why.into(), asked: 0, next: stored.map(|_| 0), no_trade: stored.is_some_and(|x| x.1 == 0.0), told: false }
    }
    /// Counted before the answer, so that whatever happens to it the next ask waits.
    pub fn ask(&mut self, now: i64) {
        self.next = Some(now + AGAIN_MIN[self.asked.min(AGAIN_MIN.len() - 1)] * 60_000);
        self.asked += 1;
    }
    /// got = (the second source's close, was there a split after that session). last = an error will not get better.
    pub fn hear(&mut self, got: Res<(f64, bool)>, within: f64, last: bool) {
        match (got, self.ours) {
            (Ok((theirs, split)), Some(ours)) => {
                (self.theirs, self.next) = (Some(theirs), None);
                (self.out, self.why) = if (ours - theirs).abs() <= within { (Outcome::Equal, String::new()) }
                    else if split || (ours / theirs).max(theirs / ours) >= OTHER_UNIT { (Outcome::NotCompared, "the two values have different units (split)".into()) }
                    else { (Outcome::Different, String::new()) };
            }
            (Err(e), _) => {
                self.why = if self.no_trade { format!("a day without trades — {e}") } else { e };
                if last || self.asked >= AGAIN_MIN.len() { self.next = None }
            }
            (Ok(_), None) => self.next = None,      // never asked without a stored bar
        }
    }
    fn json(&self, day: i64) -> Value {
        json!({"day": iso(day), "outcome": NAMES.iter().find(|x| x.0 == self.out).map(|x| x.1), "ours": self.ours, "theirs": self.theirs, "why": self.why, "asked": self.asked, "again_at": self.next, "no_trade": self.no_trade, "told": self.told})
    }
    fn from(v: &Value) -> Option<Check> {
        let price = |k: &str| if v[k].is_null() { Some(None) } else { v[k].as_f64().filter(|x| *x > 0.0).map(Some) };
        let c = Check { out: NAMES.iter().find(|x| v["outcome"] == x.1)?.0, ours: price("ours")?, theirs: price("theirs")?, why: v["why"].as_str()?.into(), asked: v["asked"].as_u64()? as usize,
            next: if v["again_at"].is_null() { None } else { Some(v["again_at"].as_i64()?) }, no_trade: v["no_trade"].as_bool()?, told: v["told"].as_bool()? };
        (c.out == Outcome::NotCompared || c.ours.is_some() && c.theirs.is_some()).then_some(c)
    }
}

/// The session to ask about now. last = the newest finished session, its bar is stored; stored = (close, volume) of a day's bar.
/// A new session ends the asking about older ones; those the service slept through come on the list with it. The newest goes first.
pub fn due(l: &mut Checks, c: &dyn Calendar, last: i64, now: i64, stored: impl Fn(i64) -> Option<(f64, f64)>) -> Option<i64> {
    let newest = l.keys().next_back().copied();
    if newest.is_none_or(|n| n < last) {
        for x in l.values_mut() { x.next = None }
        for d in (newest.map_or(last, |n| n + 1)..=last).filter(|d| c.session(*d).is_some()) { l.insert(d, Check::new(stored(d))); }
        while l.len() > KEEP { l.pop_first(); }
    }
    l.iter().rev().find(|x| x.1.next.is_some_and(|t| t <= now)).map(|x| *x.0)
}

/// Sessions without a comparison up to now. The one still being asked about and days without a trade say nothing.
fn missed(l: &Checks) -> usize {
    l.values().rev().filter(|c| c.out != Outcome::NotCompared || !c.no_trade && c.next.is_none()).take_while(|c| c.out == Outcome::NotCompared).count()
}
pub fn dead(l: &Checks) -> bool { missed(l) >= DEAD }

/// For /status.
pub fn show(name: &str, l: &Checks) -> Value { json!({"source": name, "missed_in_a_row": missed(l), "dead": dead(l), "days": days(l)}) }
fn days(l: &Checks) -> Vec<Value> { l.iter().map(|(d, c)| c.json(*d)).collect() }

/// The file: inst_id → its days.
pub fn text<'a>(all: impl Iterator<Item = (&'a String, &'a Checks)>) -> String { json!(all.filter(|x| !x.1.is_empty()).map(|(id, l)| (id.clone(), l.iter().map(|(d, c)| (d.to_string(), c.json(*d))).collect::<BTreeMap<_, _>>())).collect::<BTreeMap<_, _>>()).to_string() }
pub fn read(text: &str) -> Res<BTreeMap<String, Checks>> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let one = |l: &Value| l.as_object()?.iter().map(|(d, c)| Some((d.parse().ok()?, Check::from(c)?))).collect::<Option<Checks>>();
    v.as_object().ok_or("unknown shape")?.iter().map(|(id, l)| Ok((id.clone(), one(l).ok_or_else(|| format!("{id}: unknown shape"))?))).collect()
}
