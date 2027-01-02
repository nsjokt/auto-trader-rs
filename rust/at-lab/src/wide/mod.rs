//! Rules that look at thirty coins side by side: ranks, the distance to BTC, several exchanges at once (the bundles M72, M74 and M75 of 2026-12, moved from the archive branch).
//! A rule gives four tables (may enter / enters now, for each side) and a stop; here they become bars and signals per coin, and the fills are those of crate::sim like everywhere else.
//! shortcut: these rules are measured with `at-lab wide` only, not with the matrix or the judge — those ask for the bars of one symbol. All ninety were rejected then; a new one of this kind needs a judge that sees the whole table.
pub mod tab;
#[cfg(private)]
pub mod private;
use crate::data::{build, Bars};
use crate::sim::{pool, simulate, stats, Rules, Run, Signals, PLAIN};
use crate::Res;
use at_runtime::data::{columns, read_cols};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use tab::{Arg, Tab};

pub const COINS: [&str; 30] = ["BTC", "ETH", "SOL", "BNB", "XRP", "ADA", "DOGE", "DOT", "LINK", "AVAX", "ATOM", "POL", "LTC", "BCH", "NEAR", "UNI", "APT", "ARB", "OP", "FIL", "INJ", "SUI", "TIA", "SEI", "ICP", "AAVE", "ETC", "TRX", "XLM", "RUNE"];
/// (name, file of its hourly bars, buys only)
pub const VENUES: [(&str, &str, bool); 5] = [("binance", "{c}USDT_1h", false), ("okx", "OKX_{c}_USDT_SWAP_1H", false), ("bybit", "BYBIT_{c}USDT_1h", false), ("upbit", "{c}_KRW_1h_upbit", true), ("bithumb", "BITHUMB_{c}_KRW_1h", true)];
const H: i64 = 3600;
const LEAST: usize = 24 * 120;                                                    // a coin with fewer bars since the start is left out

/// A bundle of rules and the time it was registered for. from = hours before start that the indicators may read.
pub struct Bundle { pub id: &'static str, pub what: &'static str, pub start: i64, pub end: i64, pub warm: i64, /** reads the values made from minute bars */ pub minutes: bool, /** pair bars with the worst high and low of both legs */ pub careful: bool, pub rules: &'static [(&'static str, fn(&X) -> Rule)] }
#[cfg(private)]
pub fn all() -> &'static [&'static Bundle] { private::ALL }
#[cfg(not(private))]
pub fn all() -> &'static [&'static Bundle] { &[] }

pub enum Stop { /** share of the price */ Share(f64), /** times the average range of 24 hours */ Ranges(f64), /** prices for a long and for a short */ At(Tab, Tab) }
/// pair = coin against BTC in equal parts, short = needs a short leg (not on exchanges that only sell coins).
pub struct Rule { pub gate: [Tab; 2], pub now: [Tab; 2], pub stop: Stop, pub hold: usize, /** looks only when a bar of so many hours ends */ pub every: usize, pub pair: bool, pub short: bool, pub out: Option<[Tab; 2]> }
impl Rule {
    pub fn new(gate: [Tab; 2], now: [Tab; 2], stop: Stop, hold: usize) -> Rule { Rule { gate, now, stop, hold, every: 1, pair: false, short: false, out: None } }
    pub fn every4(self) -> Rule { Rule { every: 4, ..self } }
    pub fn pair(self) -> Rule { Rule { pair: true, short: true, ..self } }
    pub fn short(self) -> Rule { Rule { short: true, ..self } }
    pub fn out(self, long: Tab, short: Tab) -> Rule { Rule { out: Some([long, short]), ..self } }
}

#[derive(Clone)]
pub struct Px { pub o: Tab, pub h: Tab, pub l: Tab, pub c: Tab, pub v: Tab }
impl Px { fn pick(&self, k: &[usize]) -> Px { Px { o: self.o.pick(k), h: self.h.pick(k), l: self.l.pick(k), c: self.c.pick(k), v: self.v.pick(k) } } }
/// Everything read from files, on one clock: px per exchange (only coins with enough bars), and the values of Binance under their name.
pub struct World { pub t0: i64, pub n: usize, pub px: Vec<Px>, pub has: Vec<Vec<usize>>, pub own: HashMap<String, Tab> }

/// Whole hours of a time column, whatever its unit: a number of ms, or a timestamp (ns).
fn hours(x: i64) -> i64 { x / if x > 100_000_000_000_000_000 { 1_000_000_000 } else { 1000 } }
struct Clock { t0: i64, n: usize }
impl Clock {
    /// Columns of one file on the clock; of two rows for one hour the first counts.
    fn read(&self, f: &Path, time: &str, names: &[&str]) -> Res<Vec<Vec<f64>>> {
        let all: Vec<&str> = std::iter::once(time).chain(names.iter().copied()).collect();
        let mut c = read_cols(f, &all)?.into_iter();
        let t = c.next().ok_or("no time column")?.i()?;
        let (mut seen, mut to) = (vec![false; self.n], vec![usize::MAX; t.len()]);
        for (k, x) in t.iter().enumerate() {
            let (s, i) = (hours(*x), (hours(*x) - self.t0).div_euclid(H));
            if s % H == 0 && (0..self.n as i64).contains(&i) && !std::mem::replace(&mut seen[i as usize], true) { to[k] = i as usize }
        }
        c.map(|c| { let (v, mut out) = (c.f()?, vec![f64::NAN; self.n]); for (k, x) in v.iter().enumerate() { if to[k] != usize::MAX { out[to[k]] = *x } } Ok(out) }).collect()
    }
}
fn table(n: usize, cols: Vec<Vec<f64>>) -> Tab { Tab::new(n, cols.len(), cols.concat()) }

/// data = a folder with ohlcv/, funding/ and, for minute values, m74/.
pub fn world(data: &Path, b: &Bundle) -> Res<World> {
    let t0 = b.start - b.warm * H;
    if t0 % 86400 != 0 || b.end % 86400 != 0 { return Err("the clock of a bundle begins and ends at 0:00 UTC".into()) }
    let clock = Clock { t0, n: ((b.end - t0) / H) as usize };
    let (n, from) = (clock.n, b.warm as usize);
    let (mut px, mut has) = (vec![], vec![]);
    for (name, file, _) in VENUES {
        let (mut p, mut k): (Vec<Vec<Vec<f64>>>, Vec<usize>) = (vec![vec![]; 5], vec![]);
        for (i, c) in COINS.iter().enumerate() {
            let f = data.join("ohlcv").join(format!("{}.parquet", file.replace("{c}", c)));
            let got = if f.exists() { clock.read(&f, "open_time", &["open", "high", "low", "close", "volume"])? } else { vec![vec![f64::NAN; n]; 5] };
            if got[3][from..].iter().filter(|x| !x.is_nan()).count() >= LEAST { k.push(i) }
            for (a, g) in p.iter_mut().zip(got) { a.push(g) }
        }
        if k.first() != Some(&0) { return Err(format!("{name}: no bars of BTC, which every rule compares with ({})", data.display())) }
        let mut p = p.into_iter().map(|x| table(n, x));
        let mut next = || p.next().ok_or("five columns");
        px.push(Px { o: next()?, h: next()?, l: next()?, c: next()?, v: next()? });
        has.push(k);
    }
    let mut own: BTreeMap<String, Vec<Vec<f64>>> = BTreeMap::new();
    for c in COINS {
        let got = clock.read(&data.join(format!("ohlcv/{c}USDT_1h.parquet")), "open_time", &["taker_buy_base", "trades", "quote_volume"])?;
        for (k, g) in ["taker", "trades", "turnover"].iter().zip(got) { own.entry((*k).into()).or_default().push(g) }
        for (k, g) in ["funding", "funding_step", "funding_day"].iter().zip(funding(&data.join(format!("funding/{c}USDT_funding.parquet")), &clock)?) { own.entry((*k).into()).or_default().push(g) }
    }
    if b.minutes {
        let files: Vec<_> = COINS.iter().map(|c| data.join(format!("m74/feat_{c}.parquet"))).collect();
        let all = columns(&files[0])?;
        let time = all.iter().find(|x| x.starts_with("__index") || *x == "t").ok_or_else(|| format!("{}: no time column among {all:?}", files[0].display()))?;
        let names: Vec<&str> = all.iter().filter(|x| *x != time).map(String::as_str).collect();
        for f in &files { for (k, g) in names.iter().zip(clock.read(f, time, &names)?) { own.entry((*k).into()).or_default().push(g) } }
    }
    let mut own: HashMap<String, Tab> = own.into_iter().map(|(k, v)| (k, table(n, v))).collect();
    if b.minutes {
        // fills on Binance are those of the perpetual (made from its minutes); the spot close is for the distance between the two only
        own.insert("spot".into(), px[0].c.clone());
        let of = |k: &str| own.get(k).cloned().ok_or_else(|| format!("no minute value {k}"));
        (px[0].o, px[0].h, px[0].l, px[0].c) = (of("xo")?, of("xh")?, of("xl")?, of("pc")?);
    }
    Ok(World { t0, n, px, has, own })
}
/// Funding on the hour it was settled: in parts of eight hours, its step from the settlement before, and the sum of the last 24 hours.
fn funding(f: &Path, clock: &Clock) -> Res<Vec<Vec<f64>>> {
    let mut c = read_cols(f, &["timestamp", "rate"])?.into_iter();
    let (t, r) = (c.next().ok_or("no time")?.i()?, c.next().ok_or("no rate")?.f()?);
    let mut l: Vec<(i64, f64)> = t.iter().zip(r).map(|(t, r)| ((hours(*t) + H / 2).div_euclid(H) * H, r)).collect();
    l.sort_by_key(|x| x.0);
    l.dedup_by_key(|x| x.0);
    let mut out = vec![vec![f64::NAN; clock.n]; 3];
    let mut last = f64::NAN;
    for (k, (t, r)) in l.iter().enumerate() {
        let gap = if k == 0 { 8 } else { ((t - l[k - 1].0) / H).clamp(1, 8) };
        let eight = r * 8.0 / gap as f64;
        let day: f64 = l[..=k].iter().rev().take_while(|x| x.0 > t - 86400).map(|x| x.1).sum();
        let i = (t - clock.t0).div_euclid(H);
        if (0..clock.n as i64).contains(&i) { for (o, x) in out.iter_mut().zip([eight, eight - last, day]) { o[i as usize] = x } }
        last = eight;
    }
    Ok(out)
}

pub fn ranges(h: &Tab, l: &Tab, c: &Tab, n: usize) -> Tab { let p = c.shift(1); (h - l).max((h - &p).abs()).max((l - &p).abs()).mean(n) }
/// Change of the logarithm over k rows.
pub fn change(c: &Tab, k: usize) -> Tab { (c / c.shift(k)).ln() }

/// The world as one exchange sees it: its own prices, and everything else for the coins it has. BTC is column 0.
pub struct X<'a> { pub venue: usize, pub cols: Vec<usize>, pub o: Tab, pub h: Tab, pub l: Tab, pub c: Tab, pub v: Tab, pub on: Vec<Px>, w: &'a World, b: &'a Bundle }
impl<'a> X<'a> {
    pub fn new(w: &'a World, b: &'a Bundle, venue: usize) -> X<'a> {
        let cols = w.has[venue].clone();
        // a coin with too few bars on another exchange counts as absent there
        let on: Vec<Px> = w.px.iter().zip(&w.has).map(|(p, has)| { let gone = |t: &Tab| table(w.n, cols.iter().map(|c| if has.contains(c) { t.col(*c).to_vec() } else { vec![f64::NAN; w.n] }).collect()); Px { o: gone(&p.o), h: gone(&p.h), l: gone(&p.l), c: gone(&p.c), v: gone(&p.v) } }).collect();
        let p = w.px[venue].pick(&cols);
        X { venue, cols, o: p.o, h: p.h, l: p.l, c: p.c, v: p.v, on, w, b }
    }
    /// A value of Binance by name.
    pub fn own(&self, name: &str) -> Tab { self.w.own.get(name).unwrap_or_else(|| panic!("no value named {name}")).pick(&self.cols) }
    pub fn venue(&self, name: &str) -> &Px { &self.on[VENUES.iter().position(|v| v.0 == name).expect("a name of VENUES")] }
    pub fn range(&self) -> Tab { ranges(&self.h, &self.l, &self.c, 24) }
    /// +1 = all of the hour's volume on Binance was bought, −1 = all sold.
    pub fn pressure(&self) -> Tab { let v = &self.on[0].v; (2.0 * self.own("taker") - v) / v.only_if(&v.gt(0.0), f64::NAN) }
    /// The fills of a coin: (row, bar). A pair is priced in BTC.
    fn bars(&self, c: usize, pair: bool) -> (Bars, Vec<usize>) {
        let mut b = Bars { tf: H as f64, ..Default::default() };
        let mut at = vec![];
        let [o, h, l, cl, v] = [&self.o, &self.h, &self.l, &self.c, &self.v].map(|t| t.col(c));
        let [bo, bh, bl, bc] = [&self.o, &self.h, &self.l, &self.c].map(|t| t.col(0));
        for i in 0..self.w.n {
            let x = if !pair { [o[i], h[i], l[i], cl[i]] } else {
                let (a, z) = (o[i] / bo[i], cl[i] / bc[i]);
                // shortcut: without `careful` the high and low of a pair are its open and close only, so a stop is judged on closes (too kind) — that is how the first bundle was registered
                let (hi, lo) = if self.b.careful { (tab::max(h[i] / bl[i], a.max(z)), tab::min(l[i] / bh[i], a.min(z))) } else { (tab::max(a, z), tab::min(a, z)) };
                [a, hi, lo, z]
            };
            if x.iter().any(|x| x.is_nan()) { continue }
            b.push((self.w.t0 + i as i64 * H) as f64, [x[0], x[1], x[2], x[3], v[i]]);
            at.push(i);
        }
        (b, at)
    }
}

/// A coin of a rule on one exchange: its bars since the start of the bundle and what the rule says on them.
pub struct Leg { pub coin: &'static str, pub bars: Bars, pub says: Signals }
/// None = a rule that needs a short leg, on an exchange without one.
pub fn legs(x: &X, r: &Rule) -> Option<Vec<Leg>> {
    let only_long = VENUES[x.venue].2;
    if only_long && r.short { return None }
    let base = if r.pair { &x.c / x.c.only(0) } else { x.c.clone() };
    let stop = match &r.stop { Stop::Share(p) => [&base * (1.0 - p), &base * (1.0 + p)], Stop::Ranges(k) => [&x.c - *k * x.range(), &x.c + *k * x.range()], Stop::At(a, b) => [a.clone(), b.clone()] };
    Some((0..x.cols.len()).filter(|c| !(r.pair && *c == 0)).map(|c| {
        let (mut bars, mut at) = x.bars(c, r.pair);
        let early = at.partition_point(|i| *i < x.b.warm as usize);
        at.drain(..early);
        for v in [&mut bars.t, &mut bars.o, &mut bars.h, &mut bars.l, &mut bars.c, &mut bars.v] { v.drain(..early); }
        let yes = |t: &Tab, i: usize| t.at(i, c) == 1.0;
        let mut s = Signals { dir: vec![0; at.len()], line: vec![f64::NAN; at.len()], ..Default::default() };
        if let Some(o) = &r.out { s.exit = at.iter().map(|i| yes(&o[0], *i)).collect(); s.exit_short = at.iter().map(|i| yes(&o[1], *i)).collect() }
        for (k, i) in at.iter().enumerate().filter(|x| (x.1 + 1) % r.every == 0) {
            let [long, short] = [0, 1].map(|d| yes(&r.gate[d], *i) && yes(&r.now[d], *i) && r.out.as_ref().is_none_or(|o| !yes(&o[d], *i)));
            let d = match (long, short) { (true, false) => 0, (false, true) if !only_long => 1, _ => continue };
            let line = stop[d].at(*i, c);
            if line.is_finite() { (s.dir[k], s.line[k]) = (if d == 0 { 1 } else { -1 }, line) }
        }
        Leg { coin: COINS[x.cols[c]], bars, says: s }
    }).collect())
}

/// One rule on one exchange. Returns are percent of the money in the trade, after costs of 0.12% for a round trip (twice that for a pair); dear = with 0.20%, late = entered one look later.
pub struct Row { pub venue: &'static str, pub rule: &'static str, pub trades: usize, pub mean: f64, pub dear: f64, pub late: f64, pub win: f64, pub stopped: f64, pub worst: f64, /** mean of the trades opened in the last year of the bundle */ pub last: f64, /** every coin with equal money */ pub apr: f64, pub drawdown: f64 }
/// Like the originals: funding is not counted, and a stop fills on its line, or at the open beyond it.
pub fn measure(x: &X, name: &'static str, rule: fn(&X) -> Rule) -> Res<Option<Row>> {
    let r = rule(x);
    let Some(legs) = legs(x, &r) else { return Ok(None) };
    let (rules, sides) = (Rules { hold: r.hold, open_first: true, ..PLAIN }, if r.pair { 2.0 } else { 1.0 });
    let syms = legs.iter().filter(|l| l.bars.t.len() > 2).map(|l| Ok((build(l.bars.clone(), H as f64, false, &[], String::new()).map_err(|e| format!("{}: {e:?}", l.coin))?, &l.says))).collect::<Res<Vec<_>>>()?;
    let play = |cost: f64, late: usize| -> Res<Run> { Ok(pool(&syms.iter().map(|(s, g)| simulate(s, g, &rules, cost * sides, late, 0.0)).collect::<Res<Vec<_>>>()?)) };
    let (run, dear, late) = (play(0.0012, 0)?, play(0.0020, 0)?, play(0.0012, r.every)?);
    let mean = |r: &Run, from: f64| { let l: Vec<f64> = r.trades.iter().filter(|t| t.entry_t >= from).map(|t| t.ret).collect(); if l.is_empty() { f64::NAN } else { 100.0 * l.iter().sum::<f64>() / l.len() as f64 } };
    let (s, n) = (stats(&run), run.trades.len().max(1) as f64);
    Ok(Some(Row { venue: VENUES[x.venue].0, rule: name, trades: run.trades.len(), mean: mean(&run, 0.0), dear: mean(&dear, 0.0), late: mean(&late, 0.0), win: s.win,
        stopped: 100.0 * run.trades.iter().filter(|t| t.reason == "disaster_sl").count() as f64 / n, worst: run.trades.iter().map(|t| 100.0 * t.ret).fold(f64::NAN, f64::min), last: mean(&run, (x.b.end - 365 * 86400) as f64), apr: s.apr, drawdown: s.mdd_mtm }))
}
/// Every rule asked for (empty = all) on every exchange → rows and a page.
pub fn run(data: &Path, b: &Bundle, only: &[String], workers: usize) -> Res<(Vec<Row>, String)> {
    if let Some(x) = only.iter().find(|x| !b.rules.iter().any(|r| r.0 == *x)) { return Err(format!("{} has no rule {x}", b.id)) }
    let w = world(data, b)?;
    let rules: Vec<_> = b.rules.iter().filter(|r| only.is_empty() || only.iter().any(|o| o == r.0)).collect();
    let mut rows = vec![];
    for v in 0..VENUES.len() {
        let x = X::new(&w, b, v);
        for r in crate::matrix::spread(VENUES[v].0, workers, &rules, |r| measure(&x, r.0, r.1)) { if let Some(r) = r? { rows.push(r) } }
    }
    let mut md = format!("# {} — {}\n\nFrom {} to {}, thirty coins, hourly bars. Percent per trade after 0.12% for a round trip (a pair pays it twice); funding is not counted and stops have no slippage, so the truth is worse.\n\n**No verdict:** none of these rules is in use. What became of them stands at the head of their file in rust/at-lab/src/wide/private/.\n\n| Rule | Exchange | Trades | Mean | At 0.20% | One look later | Won | Stopped | Worst | Last year | A year, all coins | Deepest fall |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n", b.id, b.what, day(b.start), day(b.end));
    for r in &rules { for x in rows.iter().filter(|x| x.rule == r.0) { md += &format!("| {} | {} | {} | {:+.2}% | {:+.2}% | {:+.2}% | {:.0}% | {:.0}% | {:+.1}% | {:+.2}% | {:+.1}% | {:.1}% |\n", x.rule, x.venue, x.trades, x.mean, x.dear, x.late, x.win, x.stopped, x.worst, x.last, x.apr, x.drawdown) } }
    Ok((rows, md))
}
fn day(t: i64) -> String { at_engines::spec::iso_day(t / 86400) }
