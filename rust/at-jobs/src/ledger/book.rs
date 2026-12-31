//! The virtual book — hash-chained records and position state. Same rules and same characters as the old Python book.py (design docs/superpowers/specs/2026-12-09-live-judge-engine-design.md).
use super::js::{self, J};
use super::sha256;
use crate::{obj, Res};
use std::fs;
use std::io::Write;
use std::path::Path;

pub const FEE: f64 = 0.0005;
pub const SLIP: f64 = 0.0002;
pub const NOTIONAL: f64 = 1000.0;
pub const M: i64 = 60_000;
pub const GENESIS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// A bar [start ms, open, high, low, close, volume].
pub type Bar = (i64, [f64; 5]);
pub fn bar_j(b: &Bar) -> J { let mut v = vec![J::from(b.0)]; v.extend(b.1.map(J::from)); J::Arr(v) }

/// How to get out. cap = longest holding (coins = hours, US stocks = trading days).
pub struct Exit { pub stop: f64, pub trail: Option<(f64, f64)>, pub tp: Option<f64>, pub cap: i64 }
pub fn template(mode: &str) -> Res<Exit> {
    match mode {
        "trend" => Ok(Exit { stop: 0.03, trail: Some((0.03, 0.02)), tp: None, cap: 72 }),
        "revert" => Ok(Exit { stop: 0.02, trail: None, tp: Some(0.02), cap: 24 }),
        m => Err(format!("unknown mode {m}")),
    }
}

// ── hash chain ──
pub fn link(prev: &str, body: &J) -> String { sha256(format!("{prev}{}", body.sorted()).as_bytes()) }
/// The complete lines of a file. If it does not end in a line break (a torn line) that is an error — appending after it would break the chain.
pub fn lines(p: &Path) -> Res<Vec<J>> {
    let t = match fs::read_to_string(p) { Ok(t) => t, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]), Err(e) => return Err(format!("{}: {e}", p.display())) };
    if !t.is_empty() && !t.ends_with('\n') { return Err(format!("{}: the last line has no end — check by hand", p.display())) }
    t.lines().map(|l| js::parse(l).map_err(|e| format!("{}: {e}", p.display()))).collect()
}
pub fn tail_hash(rows: &[J]) -> Res<String> { rows.last().map_or(Ok(GENESIS.into()), |r| r.str("hash").map(String::from)) }
/// Does the chain hold — number of the first wrong line (from 0).
pub fn broken(rows: &[J]) -> Option<usize> {
    let mut prev = GENESIS.to_string();
    for (i, r) in rows.iter().enumerate() {
        let mut b = r.clone();
        let (h, p) = (b.pop("hash"), b.pop("prev"));
        if p != Some(J::Str(prev.clone())) || h != Some(J::Str(link(&prev, &b))) { return Some(i) }
        prev = link(&prev, &b);
    }
    None
}

/// Gathers lines for several files and writes them at once. Everything goes to a journal (commit.json) before being moved over, so wherever it dies the next run finishes the rest — no torn line and no line written twice.
#[derive(Default)]
pub struct Txn { files: Vec<(String, u64, String, String)>, state: Option<String> }      // name · starting position · text to append · tail of the chain
impl Txn {
    pub fn add(&mut self, root: &Path, name: &str, body: J) -> Res<()> {
        let k = match self.files.iter().position(|f| f.0 == name) {
            Some(k) => k,
            None => {
                let p = root.join(name);
                let tail = tail_hash(&lines(&p)?)?;
                let at = match p.metadata() { Ok(m) => m.len(), Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0, Err(e) => return Err(format!("{}: {e}", p.display())) };
                self.files.push((name.into(), at, String::new(), tail));
                self.files.len() - 1
            }
        };
        let f = &mut self.files[k];
        let hash = link(&f.3, &body);
        let row = body.with("prev", f.3.as_str()).with("hash", hash.as_str());
        // Python's splitlines breaks lines at these characters too — written as \u so that the old checker can read them (the hash is made from the meaning and stays the same)
        f.2 += &row.dumps().replace('\u{85}', "\\u0085").replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029");
        f.2.push('\n');
        f.3 = hash;
        Ok(())
    }
    pub fn state(&mut self, st: &J) { self.state = Some(st.indented()) }
    pub fn commit(self, root: &Path) -> Res<()> {
        let files: Vec<J> = self.files.into_iter().map(|(n, at, text, _)| obj! {"name" => n, "at" => at as i64, "text" => text}).collect();
        crate::replace(&root.join("commit.json"), &obj! {"files" => files, "state" => self.state}.dumps())?;
        finish(root)
    }
}
/// If a journal is left, writes what was not finished.
pub fn finish(root: &Path) -> Res<()> {
    let j = root.join("commit.json");
    let e = |x: std::io::Error| format!("{}: {x}", root.display());
    let t = match fs::read_to_string(&j) { Ok(t) => js::parse(&t)?, Err(x) if x.kind() == std::io::ErrorKind::NotFound => return Ok(()), Err(x) => return Err(e(x)) };
    fs::File::open(root).and_then(|d| d.sync_all()).map_err(e)?;
    for f in t.get("files").map(J::arr).ok_or("commit.json: no files — check by hand")? {
        let (name, at, text) = (f.str("name")?, f.int("at")? as usize, f.str("text")?.as_bytes());
        let p = root.join(name);
        let have = match fs::read(&p) { Ok(b) => b, Err(x) if x.kind() == std::io::ErrorKind::NotFound => vec![], Err(x) => return Err(e(x)) };
        let Some(rest) = have.get(at..).and_then(|done| text.strip_prefix(done)) else { return Err(format!("{}: the journal and the file do not fit together — check by hand", p.display())) };
        let mut f = fs::OpenOptions::new().create(true).append(true).open(&p).map_err(e)?;
        f.write_all(rest).and_then(|_| f.sync_all()).map_err(e)?;
    }
    if let Some(s) = t.get("state").and_then(J::s) { crate::replace(&root.join("state.json"), s)? }
    fs::remove_file(&j).map_err(e)
}

// ── positions ──
#[derive(Clone, Debug, PartialEq)]
pub struct Pos { pub coin: String, pub dir: i64, pub mode: String, pub confidence: i64, pub entry_ms: i64, pub entry_px: f64, pub peak_px: f64, pub trade_id: String }
impl Pos {
    pub fn j(&self) -> J { obj! {"coin" => self.coin.as_str(), "direction" => self.dir, "mode" => self.mode.as_str(), "confidence" => self.confidence, "entry_ms" => self.entry_ms, "entry_px" => self.entry_px, "peak_px" => self.peak_px, "trade_id" => self.trade_id.as_str()} }
    pub fn read(j: &J) -> Res<Pos> { Ok(Pos { coin: j.str("coin")?.into(), dir: j.int("direction")?, mode: j.str("mode")?.into(), confidence: j.int("confidence")?, entry_ms: j.int("entry_ms")?, entry_px: j.num("entry_px")?, peak_px: j.num("peak_px")?, trade_id: j.str("trade_id")?.into() }) }
    pub fn gross(&self, px: f64) -> f64 { NOTIONAL * self.dir as f64 * (px - self.entry_px) / self.entry_px }
}
pub type Book = Vec<(String, Pos)>;

#[derive(Clone, Debug, PartialEq)]
pub struct Out { pub ms: i64, pub px: f64, pub why: &'static str, pub gaps: i64 }

/// Looks for an exit on the 1m bars from the entry minute up to those ended before `until`. The order inside a bar is unknown, so: time cap (open) → stop and trail (open on a gap) → take-profit.
/// Goes through everything from the entry each time — testing early bars against the stored high would exit at a moment already past.
pub fn settle(p: &Pos, bars: &[Bar], until: i64) -> Res<Result<Pos, Out>> {
    let (t, d, e) = (template(&p.mode)?, p.dir as f64, p.entry_px);
    let (stop, tp, cap) = (e * (1.0 - d * t.stop), t.tp.map(|x| e * (1.0 + d * x)), p.entry_ms + t.cap * 3_600_000);
    let (mut peak, mut gaps, mut last) = (e, 0, p.entry_ms - M);
    for (ts, [o, h, l, ..]) in bars.iter().filter(|b| b.0 >= p.entry_ms && b.0 + M <= until) {
        gaps += ((ts - last).div_euclid(M) - 1).max(0);
        last = *ts;
        let out = |px: f64, why| Ok(Err(Out { ms: *ts, px, why, gaps }));
        if *ts >= cap { return out(*o, "time") }
        let (mut lv, mut why) = (stop, "stop");
        if let Some((arm, trail)) = t.trail {
            let tr = peak * (1.0 - d * trail);
            if d * (peak - e) / e >= arm && d * (tr - stop) > 0.0 { (lv, why) = (tr, "trail") }
        }
        if if d > 0.0 { *l <= lv } else { *h >= lv } { return out(if d > 0.0 { lv.min(*o) } else { lv.max(*o) }, why) }
        if let Some(tp) = tp { if if d > 0.0 { *h >= tp } else { *l <= tp } { return out(if d > 0.0 { tp.max(*o) } else { tp.min(*o) }, "tp") } }
        peak = if d > 0.0 { peak.max(*h) } else { peak.min(*l) };
    }
    Ok(Ok(Pos { peak_px: peak, ..p.clone() }))
}

pub enum Event { Note(J), Close(Pos, Out) }
/// Applies the decisions. None = failure (keep, no new entry), same direction = keep (with the first exit rules), opposite or flat = exit (opposite: also a new entry).
pub fn apply(book: &mut Book, decisions: &J, px: &dyn Fn(&str) -> Option<f64>, t: i64) -> Res<Vec<Event>> {
    let mut ev = vec![];
    for (coin, dec) in decisions.obj() {
        let at = book.iter().position(|x| x.0 == *coin);
        let note = |kind: &str, at: usize| Event::Note(obj! {"type" => kind, "coin" => coin.as_str(), "trade_id" => book[at].1.trade_id.as_str()});
        if *dec == J::Null { if let Some(k) = at { ev.push(note("hold_failed", k)) } continue }
        let want = match dec.str("direction")? { "long" => 1, "short" => -1, "flat" => 0, x => return Err(format!("unknown direction {x}")) };
        if let Some(k) = at.filter(|k| book[*k].1.dir == want) { ev.push(note("hold", k)); continue }
        let price = || px(coin).ok_or_else(|| format!("{coin}: no fill price"));
        if let Some(k) = at { let x = price()?; ev.push(Event::Close(book.remove(k).1, Out { ms: t, px: x, why: "signal", gaps: 0 })) }
        if want != 0 {
            let x = price()?;
            let p = Pos { coin: coin.clone(), dir: want, mode: dec.str("mode")?.into(), confidence: dec.int("confidence")?, entry_ms: t, entry_px: x, peak_px: x, trade_id: format!("{coin}-{t}") };
            ev.push(Event::Note(obj! {"type" => "entry", "coin" => coin.as_str(), "position" => p.j()}));
            book.push((coin.clone(), p));
        }
    }
    Ok(ev)
}
