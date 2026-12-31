//! Bar files → bars for a test: find, read, check, fingerprint. A candidate sees only bars that come from here.
use crate::Res;
use at_data::{calendar::iso, query::adjust, store::{Series, Store}, venue::Place};
use at_runtime::data::{columns, read_cols, read_funding};
use at_runtime::replay::iso_naive;
use std::collections::BTreeSet;
use std::path::Path;

/// Longest time between funding settlements — up to this long after the last one, there may simply be no next one yet.
const FUND_S: f64 = 8.0 * 3600.0;
const MIN_MS: i64 = 60_000;
const DAY: f64 = 86400.0;
/// The copy of the quote store the running service leaves here every day (at-data snapshot.rs).
const COPY: &str = "market_snapshot/market";
/// The holes the exchange has no bars for either: file → [first missing bar, next bar] (ms). `at-lab data --fetch` asks and writes it.
const HOLES: &str = "holes.json";
/// A bar that opens this many times above or below the close before it is another unit or another coin's data. In the 1,116 coin files of 2026-12-31 the widest real step was 1.97 and the next ones 10 and 1000, two coins with a new unit.
/// shortcut: a new unit of less than 2 to 1 passes, look closer when one turns up.
const JUMP: f64 = 2.0;
const COLS: [&str; 6] = ["open_time", "open", "high", "low", "close", "volume"];

/// Finished bars, oldest first. t = bar start (s), tf = bar length (s). rate = the last funding rate settled before that bar closes (spot, or before the first settlement = NaN).
#[derive(Clone, Debug, Default)]
pub struct Bars { pub tf: f64, pub t: Vec<f64>, pub o: Vec<f64>, pub h: Vec<f64>, pub l: Vec<f64>, pub c: Vec<f64>, pub v: Vec<f64>, pub rate: Vec<f64>, /** smallest price step (guessed by places from the whole file). 0 = not measured */ pub tick: f64 }
impl Bars {
    pub fn places(&self) -> f64 { at_pine::play::places([&self.o, &self.h, &self.l, &self.c].into_iter().flatten()) }
    pub(crate) fn push(&mut self, t: f64, x: [f64; 5]) { self.t.push(t); self.o.push(x[0]); self.h.push(x[1]); self.l.push(x[2]); self.c.push(x[3]); self.v.push(x[4]); }
    pub(crate) fn row(&self, i: usize) -> [f64; 5] { [self.o[i], self.h[i], self.l[i], self.c[i], self.v[i]] }
    /// The spans without bars between the first and the last: (first missing bar, next bar), ms.
    fn holes(&self) -> Vec<(i64, i64)> { self.t.windows(2).filter(|w| w[1] - w[0] > self.tf).map(|w| (((w[0] + self.tf) * 1000.0) as i64, (w[1] * 1000.0) as i64)).collect() }
    pub(crate) fn cut(&mut self, n: usize) { for x in [&mut self.t, &mut self.o, &mut self.h, &mut self.l, &mut self.c, &mut self.v, &mut self.rate] { x.truncate(n) } }
}

/// One symbol: signal bars + fill bars (may be the same). next[k] = index of the fill bar at the open after signal bar k, per = fill bars in one signal bar.
/// With separate fill bars, missing hours are filled with NaN bars so that index = time. acc = sum of funding rates settled up to the start of that bar.
#[derive(Clone, Debug)]
pub struct Sym { pub sig: Bars, pub path: Bars, pub next: Vec<usize>, pub per: usize, pub acc: Vec<f64>, pub from: f64, pub print: String }

/// Why a cell cannot be run: it does not fit at all / there is no data / data or run went wrong.
#[derive(Clone, Debug, PartialEq)]
pub enum No { NotFor(String), Missing(String), Bad(String) }

pub fn secs(tf: &str) -> Res<f64> { Ok(match tf { "1h" => 3600.0, "2h" => 7200.0, "4h" => 14400.0, "8h" => 28800.0, "1d" => 86400.0, _ => return Err(format!("unknown interval {tf} (1h·2h·4h·8h·1d)")) }) }

fn file(venue: &str, market: &str, base: &str, tf: &str) -> Option<String> {
    Some(match (venue, market) {
        ("binance", "spot") => format!("ohlcv/{base}USDT_{tf}.parquet"), ("binance", "perp") => format!("futures/{base}USDT_{tf}_fut.parquet"),
        ("upbit", "spot") => format!("ohlcv/{base}_KRW_{tf}_upbit.parquet"), ("okx", "perp") => format!("ohlcv/OKX_{base}_USDT_SWAP_{}.parquet", tf.to_uppercase()),
        ("bybit", "perp") => format!("ohlcv/BYBIT_{base}USDT_{tf}.parquet"), _ => return None,
    })
}

/// One bar file exactly as written. A bar not finished yet is left out.
fn raw(f: &Path, tf: f64, now: f64) -> Res<Bars> {
    let mut c = read_cols(f, &COLS)?.into_iter();
    let mut next = || c.next().ok_or_else(|| format!("{}: no column", f.display()));
    let t: Vec<f64> = next()?.i().map_err(|e| format!("{}: not one bar, or an empty time ({e})", f.display()))?.into_iter().map(|x| x.div_euclid(1000) as f64 / 1e6).collect();
    let mut b = Bars { tf, t, o: next()?.f()?, h: next()?.f()?, l: next()?.f()?, c: next()?.f()?, v: next()?.f()?, ..Default::default() };
    b.cut(b.t.partition_point(|t| t + tf <= now));
    if b.t.is_empty() { return Err(format!("{}: no closed bar", f.display())) }
    Ok(b)
}
/// Every fault of the bars: times out of order, repeated or off the interval, odd values, a bar that does not go on from the one before.
fn faults(b: &Bars) -> Vec<String> {
    let (tf, at) = (b.tf, |t: f64| iso_naive((t * 1e6) as i64));
    let mut out: Vec<String> = b.t.windows(2).filter(|w| w[1] - w[0] < tf || (w[1] - w[0]) % tf != 0.0).map(|w| format!("bar times go back or the gap is wrong {} → {}", at(w[0]), at(w[1]))).collect();
    for i in 0..b.t.len() {
        let [o, h, l, c, v] = b.row(i);
        if !([o, h, l, c].iter().all(|x| x.is_finite() && *x > 0.0) && v.is_finite() && v >= 0.0 && h >= o.max(c) && l <= o.min(c)) { out.push(format!("odd values in bar {} {:?}", at(b.t[i]), b.row(i))) }
        let before = if i > 0 { b.c[i - 1] } else { o };
        if o > 0.0 && before > 0.0 && (o / before).max(before / o) > JUMP { out.push(format!("bar {} opens at {o}, the one before closed at {before} — another unit, or another coin's data", at(b.t[i]))) }
    }
    out
}
type Spans = std::collections::BTreeMap<String, Vec<(i64, i64)>>;
fn asked(data: &Path) -> Res<Spans> {
    let p = data.join(HOLES);
    if !p.exists() { return Ok(Spans::new()) }
    std::fs::read_to_string(&p).map_err(|e| e.to_string()).and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string())).map_err(|e| format!("{}: {e}", p.display()))
}
/// The holes nobody has asked the exchange about.
fn unasked(data: &Path, f: &str, b: &Bars) -> Res<Vec<(i64, i64)>> {
    let (mut l, known) = (b.holes(), asked(data)?);
    l.retain(|h| !known.get(f).is_some_and(|k| k.iter().any(|k| k.0 <= h.0 && h.1 <= k.1)));
    Ok(l)
}
fn count(l: &[(i64, i64)], tf: f64) -> usize { l.iter().map(|h| ((h.1 - h.0) as f64 / 1000.0 / tf) as usize).sum() }
fn never(l: &[(i64, i64)], tf: f64) -> String { format!("{} missing bars the exchange was never asked about, the first {}", count(l, tf), l.first().map_or(String::new(), |h| iso_naive(h.0 * 1000))) }

/// One bar file. An error when it is empty or has even one fault — nothing is repaired while reading.
fn read(f: &Path, tf: f64, now: f64) -> Res<Bars> {
    let mut b = raw(f, tf, now)?;
    if let Some(e) = faults(&b).first() { return Err(format!("{}: {e}", f.display())) }
    b.tick = b.places();
    Ok(b)
}

/// Joins shorter bars (at UTC boundaries). Only full groups.
pub fn merge(b: &Bars, tf: f64) -> Bars {
    let (mut out, need, mut i) = (Bars { tf, tick: b.tick, ..Default::default() }, (tf / b.tf) as usize, 0);
    while i < b.t.len() {
        let t = (b.t[i] / tf).floor() * tf;
        let n = b.t[i..].iter().take_while(|x| **x < t + tf).count();
        let g: Vec<[f64; 5]> = (i..i + n).map(|k| b.row(k)).filter(|x| !x[0].is_nan()).collect();
        if g.len() == need { out.push(t, [g[0][0], g.iter().map(|x| x[1]).fold(f64::MIN, f64::max), g.iter().map(|x| x[2]).fold(f64::MAX, f64::min), g[need - 1][3], g.iter().map(|x| x[4]).sum()]) }
        i += n;
    }
    out
}

/// Without a file of that interval (or with closes only), shorter bars that can be joined.
fn find(data: &Path, venue: &str, market: &str, base: &str, tf: &str) -> Result<(String, f64), No> {
    let want = secs(tf).map_err(No::Bad)?;
    for (k, s) in [(tf, want), ("1h", 3600.0), ("4h", 14400.0)] {
        let Some(f) = file(venue, market, base, k).filter(|f| s <= want && data.join(f).exists()) else { continue };
        let have = columns(&data.join(&f)).map_err(No::Bad)?;
        if COLS.iter().all(|c| have.iter().any(|h| h == c)) { return Ok((f, s)) }
    }
    Err(No::Missing(format!("{venue}/{market} {base} no {tf} bars (nor shorter ones) — at-lab data --fetch --venues {venue} --markets {market} --targets {base} --tfs {tf} gets them")))
}

/// Funding history of a perpetual (ms, rate) — before its own history starts, that of binance.
pub(crate) fn funding(data: &Path, venue: &str, base: &str) -> Result<Vec<(i64, f64)>, No> {
    let (real, all) = (data.join(format!("futures/{}_{base}USDT_funding.parquet", venue.to_uppercase())), data.join(format!("futures/{base}USDT_funding_full.parquet")));
    if !all.exists() || (venue != "binance" && !real.exists()) { return Err(No::Missing(format!("{venue} {base} no funding history"))) }
    let fund = read_funding(&real, &all).map_err(|e| No::Bad(format!("{venue} {base} funding history: {e}")))?;
    if fund.is_empty() { return Err(No::Bad(format!("{venue} {base} the funding history is empty"))) }
    if let Some(w) = fund.windows(2).find(|w| !(MIN_MS..=FUND_S as i64 * 1000 + MIN_MS).contains(&(w[1].0 - w[0].0))) { return Err(No::Bad(format!("{venue} {base} the funding history overlaps or has a hole: {} → {}", iso_naive(w[0].0 * 1000), iso_naive(w[1].0 * 1000)))) }
    Ok(fund)
}

/// Daily bars of a stock from the copy of the quote store, dated by its exchange (t = that day, 0:00) and without the jumps of splits and dividends — as if every dividend had bought more of it. A trading day without a bar is a failure.
fn stock(data: &Path, venue: &str, market: &str, base: &str, tf: &str, now: f64) -> Result<(Bars, String), No> {
    let s = Series::new(venue, market, base, tf).map_err(No::NotFor)?;
    let cal = s.calendar().ok_or_else(|| No::NotFor(format!("{}: no stock market", s.key)))?;
    let store = Store { root: data.join(COPY) };
    if !store.root.join(&s.key).exists() { return Err(No::Missing(format!("{} is not in the copy of the quote store", s.key))) }
    if !store.root.join("actions").is_dir() { return Err(No::Bad(format!("{}: no folder actions — this copy is from before splits and dividends were copied, the next daily copy brings them", store.root.display()))) }
    let bad = |e: String| No::Bad(e);
    let (mut rows, acts, done) = (store.read(&s).map_err(bad)?, store.actions(&s).map_err(bad)?, cal.last_done((now * 1000.0) as i64));
    rows.retain(|r| cal.day_of(r.open_time) <= done);
    let (Some(a), Some(z)) = (rows.first().map(|r| r.open_time), rows.last().map(|r| r.open_time)) else { return Err(No::Bad(format!("{}: no closed bar", s.key))) };
    if let Some(k) = cal.known_to().filter(|k| cal.day_of(z) > *k) { return Err(No::Bad(format!("{}: the closed days of this market are known up to {} only", s.key, iso(k)))) }
    let have: BTreeSet<i64> = rows.iter().map(|r| r.open_time).collect();
    let want: BTreeSet<i64> = cal.opens(a, z).into_iter().collect();
    let day = |t: &i64| iso(cal.day_of(*t));
    let gone: Vec<String> = want.difference(&have).map(day).collect();
    if let Some(d) = gone.first() { return Err(No::Bad(format!("{}: {} trading day{} without a bar, the first {d}", s.key, gone.len(), if gone.len() > 1 { "s" } else { "" }))) }
    if let Some(t) = have.difference(&want).next() { return Err(No::Bad(format!("{}: a bar on {}, when the exchange was closed", s.key, day(t)))) }
    let mut b = Bars { tf: DAY, ..Default::default() };
    for r in adjust(&rows, &acts, true) { b.push(cal.day_of(r.open_time) as f64 * DAY, [r.open, r.high, r.low, r.close, r.base_vol]) }
    let bytes: Vec<u8> = (0..b.t.len()).flat_map(|i| [b.t[i]].into_iter().chain(b.row(i))).flat_map(f64::to_le_bytes).collect();
    let n = |f: fn(&at_data::query::Action) -> bool| acts.iter().filter(|x| f(x)).count();
    let print = format!("{} {} bars last {} sha1 {} · every trading day there · prices without {} split(s) and {} dividend(s)", s.key, b.t.len(), day(&z), &at_ops::settle::sha1(&bytes).map_err(No::Bad)?[..12], n(|x| x.split > 0.0), n(|x| x.dividend > 0.0));
    Ok((b, print))
}

/// Reads one symbol. path = interval of the bars for fills ("" = the signal bars) — when given, the signal bars are made by joining those too. Bars that end after now are left out.
pub fn load(data: &Path, (venue, market, base): (&str, &str, &str), tf: &str, path: &str, now: f64) -> Result<Sym, No> {
    if market == "equity" {
        if !["", tf].contains(&path) { return Err(No::NotFor(format!("stocks have daily bars only, not the {path} bars its fills are looked at on"))) }
        let (mut b, print) = stock(data, venue, market, base, tf, now)?;
        if let Some(e) = faults(&b).first() { return Err(No::Bad(format!("{print}: {e}"))) }
        b.tick = b.places();
        let mut s = build(b, DAY, false, &[], print)?;
        for i in 0..s.path.t.len() { if s.path.v[i] == 0.0 { s.path.o[i] = f64::NAN } }      // halted: a price stands there, but nobody could trade at it (the signal still sees the bar)
        return Ok(s)
    }
    let look = if path.is_empty() { tf } else { path };
    let (f, step) = find(data, venue, market, base, look)?;
    let (raw, want) = (read(&data.join(&f), step, now).map_err(No::Bad)?, secs(tf).map_err(No::Bad)?);
    let bytes = std::fs::read(data.join(&f)).map_err(|e| No::Bad(format!("{f}: {e}")))?;
    let mut print = format!("{f} {} bars last {} sha1 {}", raw.t.len(), iso_naive((raw.t[raw.t.len() - 1] * 1e6) as i64), &at_ops::settle::sha1(&bytes).map_err(No::Bad)?[..12]);
    let mut fund = vec![];
    if market == "perp" {
        fund = funding(data, venue, base)?;
        print += &format!(" · funding {} times last {}{}", fund.len(), iso_naive(fund[fund.len() - 1].0 * 1000), if venue == "binance" { "" } else { " (binance's before its own history starts)" });
    }
    let new = unasked(data, &f, &raw).map_err(No::Bad)?;
    if !new.is_empty() { return Err(No::Bad(format!("{f}: {} — at-lab data --fetch --venues {venue} --markets {market} --targets {base} --tfs {look}", never(&new, step)))) }
    let gone = count(&raw.holes(), step);
    if gone > 0 { print += &format!(" · missing bars {gone}, not on the exchange either") }
    build(raw, want, !path.is_empty(), &fund, print)
}

/// Bars read → signal bars and fill bars.
pub fn build(mut raw: Bars, tf: f64, split: bool, fund: &[(i64, f64)], print: String) -> Result<Sym, No> {
    let step = raw.tf;
    if let Some(x) = fund.last() { let z = x.0 as f64 / 1000.0; raw.cut(raw.t.partition_point(|t| t + step <= (z / 3600.0).floor() * 3600.0 + FUND_S)) }      // time after the end of the settlement history is not taken as funding 0
    let mut sig = if tf > step { merge(&raw, tf) } else { raw.clone() };
    if sig.t.len() < 2 { return Err(No::Bad(format!("{print}: only {} usable bars", sig.t.len()))) }
    let before = |t: f64, same: bool| fund.partition_point(|x| { let s = x.0 as f64 / 1000.0; s < t || (same && s == t) });
    sig.rate = sig.t.iter().map(|t| match before(t + tf, false) { 0 => f64::NAN, n => fund[n - 1].1 }).collect();
    let mut path = if split { Bars { tf: step, ..Default::default() } } else { sig.clone() };
    if split {
        for i in 0..raw.t.len() {
            while path.t.last().is_some_and(|t| t + step < raw.t[i]) { path.push(raw.t[0] + path.t.len() as f64 * step, [f64::NAN; 5]) }
            path.push(raw.t[i], raw.row(i));
        }
    }
    let next = (0..sig.t.len()).map(|k| if split { ((sig.t[k] + tf - path.t[0]) / step) as usize } else { k + 1 }).collect();
    let sums: Vec<f64> = std::iter::once(0.0).chain(fund.iter().scan(0.0, |a, x| { *a += x.1; Some(*a) })).collect();
    let acc = path.t.iter().map(|t| sums[before(*t, true)]).collect();
    Ok(Sym { sig, next, per: if split { (tf / step) as usize } else { 1 }, acc, from: fund.first().map_or(f64::MIN, |x| x.0 as f64 / 1000.0 - FUND_S), path, print })
}

impl Sym {
    /// [start of the first bar, end of the last bar).
    pub fn span(&self) -> (f64, f64) { (self.path.t[0].max(self.from), self.path.t[self.path.t.len() - 1] + self.path.tf) }
    /// Only bars finished by z — signals cannot see beyond it either.
    pub fn until(&self, z: f64) -> Sym {
        let (mut s, end) = (self.clone(), |b: &Bars| b.t.partition_point(|t| t + b.tf <= z));
        let (a, b) = (end(&s.sig), end(&s.path));
        s.sig.cut(a);
        s.next.truncate(a);
        s.path.cut(b);
        s.acc.truncate(b);
        s
    }
}

// ── data check (at-lab data) — looks beforehand, by the same rules as above, at the files the cells will read ──
const PLACES: [(&str, &str); 5] = [("binance", "spot"), ("binance", "perp"), ("upbit", "spot"), ("okx", "perp"), ("bybit", "perp")];
/// Folder names of the stock markets that are kept.
fn stocks() -> impl Iterator<Item = &'static str> { Place::ALL.iter().filter(|p| p.stocks().is_some()).map(|p| p.folder().0) }
const TFS: [&str; 5] = ["1h", "2h", "4h", "8h", "1d"];
/// Without chosen symbols only the end of these three is judged — among the rest are files that stopped with a delisting (bad values are looked for in all).
const WATCH: [&str; 3] = ["BTC", "ETH", "SOL"];
/// Stale when the data ended more than this many days ago. Values of the old data catalogue (archive branch, core/data_catalog.py max_age_d).
fn limit(venue: &str, market: &str) -> f64 { if venue == "okx" || (venue, market) == ("binance", "spot") { 2.0 } else { 7.0 } }
const FUND_LIMIT: f64 = 3.0;

/// One file checked. file = the one really read (may have shorter bars), end = end of the last bar or last settlement (s, NaN when unknown), cut = saved before its last bar closed, so its values are not complete (the next fetch corrects it — only said, not counted as failed), judged = do stale, missing and holes nobody asked the exchange about count as failed too, step = length of the bars in the file (0 = no bar file of ours), start = not there, but asked for by name: --fetch makes it.
#[derive(Clone, Debug)]
pub struct Item { pub place: String, pub base: String, pub file: String, pub end: f64, pub gone: usize, pub step: f64, pub state: &'static str, pub why: String, pub cut: bool, pub judged: bool, pub start: bool }
impl Item { pub fn fails(&self) -> bool { self.state == "defect" || self.judged && self.state != "ok" } }

/// An empty list = all. With chosen symbols only those, and all of them are judged.
pub fn check(data: &Path, [venues, markets, bases, tfs]: [&[String]; 4], workers: usize, now: f64) -> Res<Vec<Item>> {
    for (l, all) in [(venues, PLACES.iter().map(|p| p.0).chain(stocks()).collect()), (markets, PLACES.iter().map(|p| p.1).chain(["equity"]).collect()), (tfs, TFS.to_vec())] { if let Some(x) = l.iter().find(|x| !all.contains(&x.as_str())) { return Err(format!("unknown exchange, market or interval {x:?}")) } }
    let on = |l: &[String], x: &str| l.is_empty() || l.iter().any(|y| y == x);
    let mut names = vec![];
    for d in ["ohlcv", "futures"] { names.extend(at_ops::ls(&data.join(d))?.iter().map(|p| format!("{d}/{}", p.file_name().unwrap_or_default().to_string_lossy()))) }
    // Symbols that have a file of this form + those to be judged
    let who = |shape: String| -> BTreeSet<String> {
        if !bases.is_empty() { return bases.iter().cloned().collect() }
        let (a, z) = shape.split_once('*').unwrap_or_default();
        names.iter().filter_map(|n| n.strip_prefix(a)?.strip_suffix(z)).filter(|b| !b.is_empty() && b.bytes().all(|c| c.is_ascii_alphanumeric())).chain(WATCH).map(String::from).collect()
    };
    let mut jobs = vec![];
    for (v, m) in PLACES.into_iter().filter(|p| on(venues, p.0) && on(markets, p.1)) {
        for tf in TFS.into_iter().filter(|t| on(tfs, t)) { jobs.extend(who(file(v, m, "*", tf).unwrap_or_default()).into_iter().map(|b| (v, m, tf, b))) }
        if m == "perp" { jobs.extend(who(if v == "binance" { "futures/*USDT_funding_full.parquet".into() } else { format!("futures/{}_*USDT_funding.parquet", v.to_uppercase()) }).into_iter().map(|b| (v, m, "funding", b))) }
    }
    // Stocks: the ones that are kept (all judged), and those asked for by name with their market
    for (v, p) in stocks().map(|v| (v, data.join(COPY).join(v).join("equity"))) {
        if !(on(venues, v) && on(markets, "equity") && on(tfs, "1d")) { continue }
        let mut l: BTreeSet<String> = if p.exists() { at_ops::ls(&p)?.iter().map(|x| x.file_name().unwrap_or_default().to_string_lossy().into_owned()).filter(|b| on(bases, b)).collect() } else { BTreeSet::new() };
        if !venues.is_empty() { l.extend(bases.iter().cloned()) }
        jobs.extend(l.into_iter().map(|b| (v, "equity", "1d", b)));
    }
    if jobs.is_empty() { return Err("no data to look at — check exchange and market".into()) }
    Ok(crate::matrix::spread("data check", workers, &jobs, |(v, m, tf, b)| {
        let mut i = Item { place: format!("{v}/{m} {tf}"), base: b.clone(), file: String::new(), end: f64::NAN, gone: 0, step: 0.0, state: "ok", why: String::new(), cut: false, judged: !bases.is_empty() || *m == "equity" || WATCH.contains(&b.as_str()), start: false };
        let look = |i: &mut Item| -> Result<f64, No> {
            if *m == "equity" {
                i.file = format!("{COPY}/{v}/{m}/{b}/{tf}");
                let (bars, _) = stock(data, v, m, b, tf, now)?;
                i.end = bars.t[bars.t.len() - 1] + DAY;
                return match faults(&bars).first() { Some(e) => Err(No::Bad(e.clone())), None => Ok(limit(v, m)) }
            }
            if *tf == "funding" { i.file = if *v == "binance" { format!("futures/{b}USDT_funding_full.parquet") } else { format!("futures/{}_{b}USDT_funding.parquet", v.to_uppercase()) }; i.end = funding(data, v, b)?.last().map_or(f64::NAN, |x| x.0 as f64 / 1000.0); return Ok(FUND_LIMIT) }
            let (f, step) = find(data, v, m, b, tf)?;
            i.file = f;
            let bars = raw(&data.join(&i.file), step, now).map_err(No::Bad)?;
            (i.end, i.gone, i.step) = (bars.t[bars.t.len() - 1] + step, count(&bars.holes(), step), step);
            let saved = data.join(&i.file).metadata().and_then(|m| m.modified()).map_err(|e| No::Bad(format!("{}: unknown when it was saved {e}", i.file)))?;
            i.cut = saved < std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(i.end.max(0.0));
            let l = faults(&bars);
            if let Some(e) = l.first() { return Err(No::Bad(format!("{} places, the first = {e}", l.len()))) }
            i.why = Some(unasked(data, &i.file, &bars).map_err(No::Bad)?).filter(|l| !l.is_empty()).map_or(String::new(), |l| never(&l, step));
            Ok(limit(v, m))
        };
        match look(&mut i) {
            Ok(days) if now - i.end > days * DAY => (i.state, i.why) = ("stale", [format!("{:.1} days old (limit {days} days)", (now - i.end) / DAY), i.why.clone()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ")),
            Ok(_) => if !i.why.is_empty() { i.state = "holes" },
            Err(No::Bad(w)) => (i.state, i.why) = ("defect", w),
            Err(No::Missing(w) | No::NotFor(w)) => {
                (i.state, i.why, i.start) = ("none", w, !bases.is_empty() && *m != "equity");
                if i.start && *tf != "funding" { (i.file, i.step) = (file(v, m, b, tf).unwrap_or_default(), secs(tf).unwrap_or(0.0)) }      // both are known: the job was made from the same lists
            }
        }
        i
    }))
}

/// Makes the files that are missing for a symbol asked for by name, continues stale files and those with an incomplete last bar (the judged ones) from the exchange, then asks it for the bars missing in between. Returns = why some were not received. Old bars whose values changed are named — earlier results measured on that data change.
pub fn fetch(data: &Path, l: &[Item], get: at_jobs::web::Get, pause: std::time::Duration, now: f64) -> Vec<String> {
    let old: std::collections::BTreeMap<&str, (f64, bool, bool)> = l.iter().filter(|i| i.start || i.judged && (["stale", "holes"].contains(&i.state) || i.cut)).map(|i| (i.file.as_str(), (i.step, i.state != "holes" || i.cut, i.start))).collect();
    let src = at_jobs::replay_data::Src { data, now: (now * 1000.0) as i64, get, pause };
    let ask = |f: &str, step: f64| -> Res<()> {
        let new = unasked(data, f, &raw(&data.join(f), step, now)?)?;
        if new.is_empty() { return Ok(()) }
        let none = src.fill(f, &new)?;
        println!("{f}: {}. It has {} of them, now stored; the rest are not there either", never(&new, step), count(&new, step) - count(&none, step));
        let mut all = asked(data)?;
        let k = all.entry(f.to_string()).or_default();
        k.extend(none);
        k.sort_unstable();
        at_ops::replace(&data.join(HOLES), &serde_json::to_string(&all).map_err(|e| e.to_string())?)
    };
    old.into_iter().filter_map(|(f, (step, ext, start))| match if f.starts_with(COPY) { Err("stocks come from the copy of the quote store, which the running service makes once a day — not fetched here".into()) } else { if start { println!("starting {f}, from the first bar the exchange has (up to a few minutes)"); src.start(f).map(|_| vec![]) } else if ext { src.file(f) } else { Ok(vec![]) }.and_then(|x| if step > 0.0 { ask(f, step).map(|_| x) } else { Ok(x) }) } {
        Err(e) => Some(format!("{f}: {e}")),
        Ok(_) if !ext => None,
        Ok(x) => { println!("fetched {f}{}", x.first().map_or(String::new(), |t| format!(" · ⚠️ {} stored bars differed from the exchange and were replaced (the first {})", x.len(), iso_naive(t * 1000)))); None }
    }).collect()
}

/// One line per judged file and per fault, the rest one line per place.
pub fn table(l: &[Item]) -> String {
    let mut out = "| place | symbol | end (UTC) | missing bars | verdict | file read · why |\n|---|---|---|---|---|---|\n".to_string();
    for g in l.chunk_by(|a, b| a.place == b.place) {
        for i in g.iter().filter(|i| i.judged || i.fails()) {
            out += &format!("| {} | {} | {} | {} | {} | {} |\n", i.place, i.base, if i.end.is_finite() { iso_naive((i.end * 1e6) as i64)[..16].to_string() } else { "unknown".into() }, i.gone, i.state, [i.file.as_str(), &i.why, if i.cut { "the last bar was saved before it closed" } else { "" }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · "));
        }
        let rest: Vec<&Item> = g.iter().filter(|i| !i.judged && !i.fails()).collect();
        if !rest.is_empty() { out += &format!("| {} | {} others | | {} | ok {} · holes {} · stale {} · none {} | the end is not judged · last bar saved before it closed {} |\n", g[0].place, rest.len(), rest.iter().map(|i| i.gone).sum::<usize>(), rest.iter().filter(|i| i.state == "ok").count(), rest.iter().filter(|i| i.state == "holes").count(), rest.iter().filter(|i| i.state == "stale").count(), rest.iter().filter(|i| i.state == "none").count(), rest.iter().filter(|i| i.cut).count()) }
    }
    out
}
