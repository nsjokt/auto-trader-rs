//! (variant, time of the cycle, raw data) → prompt. A pure function. Uses only bars closed and values out at that time, and too little data is an error — never filled with blanks or 0.
use super::raw::{Coin, Metric, Raw, DAY, HOUR, MIN};
use super::{confirm, select, Bundle, Config, Line, Variant, STEP};
use crate::data::Bars;
use crate::ledger::{iso_ms, np};
use crate::Res;
use at_jobs::ledger::collect::COINS;
use at_jobs::ledger::js::{round, J};
use at_jobs::obj;
use at_pine::rt::{Cx, Feed, Sym};
use at_pine::{ta, Bar};
use std::ops::Range;
use std::rc::Rc;

/// The masked names.
pub const LABELS: [&str; 3] = ["A", "B", "C"];
/// The instructions of the live ledger (at-jobs ledger/judge.rs) with only names and news taken out. The two lines the masking needs (units of price and volume, do not guess) come from the old anon_backtest.
const ASK: &str = r#"You are a crypto perpetual-futures trader deciding, for each of three anonymous assets A, B and C, what to do for the next 4 hours.
Dates, names and absolute price levels are hidden on purpose: prices are scaled so the latest 4h close = 100, volume and open interest are relative to their averages.
Use ONLY the data in this prompt (market bars, funding, open interest, long/short ratio, Fear & Greed index).
Do not use tools, files, shell or web search. Do not try to guess which assets these are.
For each asset choose:
- direction: long, short or flat
- mode: trend (stop -3%, trailing 2% after +3%, max 72h) or revert (stop -2%, take profit +2%, max 24h) or flat
- confidence: 1 (coin flip) to 5 (very sure)
- reason: one or two sentences
Reply with JSON only: {"A": {...}, "B": {...}, "C": {...}}.
"#;
const GUESS: &str = r#"Below are real market data of three crypto perpetual futures A, B and C. Dates, names and absolute price levels are hidden: prices are scaled so the latest 4h close = 100, volume and open interest are relative to their averages.
Which coin is each asset, and in which year and month does the latest bar fall? Always give your single best guess, even if unsure.
Use ONLY the data in this prompt. Do not use tools, files, shell or web search.
Reply with JSON only: {"A": coin ticker, "B": coin ticker, "C": coin ticker, "year": number, "month": number}.
"#;
const DATA: &str = "DATA (bars are [open, high, low, close, relative_volume], oldest first, completed bars only; funding_pct = latest settled 8h funding rate in percent; open_interest_vs_avg30d = 1 means its 30-day average; long_short = long/short account ratio):\n";
/// Number of bars after which the start of a running mean (EMA, RMA) has worn off. The share left of EMA50's first value is below one millionth.
const WARM: usize = 400;
/// How old the last bar may be when Upbit was down for maintenance (two of 5–6 hours in this span).
const KRW_OLD: i64 = 7 * HOUR;
const SEED: u32 = 105;

fn seed(base: u32, t: i64) -> u32 { base.wrapping_add((t / 1000) as u32) }
/// Masked name → symbol. In the same cycle every variant uses the same shuffle.
pub fn labels(t: i64) -> Vec<(&'static str, usize)> { LABELS.into_iter().zip(np::Rng::new(seed(SEED, t)).shuffled(&[0.0, 1.0, 2.0]).into_iter().map(|x| x as usize)).collect() }
/// The cycle noise borrows its values from: 3–30 days **before**. Borrowed from later ones, the future would be mixed in and they would no longer be meaningless.
pub fn donor(t: i64) -> Res<i64> {
    if ![select(), confirm()].iter().any(|w| w.contains(&t)) { return Err(format!("{} is no cycle of the registered spans", iso_ms(t))) }
    Ok(t - 3 * DAY - np::Rng::new(seed(10 * SEED, t)).below(27 * 6 + 1) as i64 * STEP)
}

pub fn prompt(cfg: &Config, v: &Variant, t: i64, raw: &Raw) -> Res<String> {
    let shown = v.show.iter().map(|b| cfg.bundle(b)).collect::<Res<Vec<_>>>()?;
    let notes: String = shown.iter().filter(|b| !b.note.is_empty()).map(|b| format!("Extra data per asset, {}\n", b.note)).collect();
    Ok(format!("{ASK}{notes}{DATA}{}", data(&shown, v.shuffled, t, raw)?.compact()))
}
/// Does the masking leak: gives the base data and lets the model guess symbol and month.
pub fn guess(cfg: &Config, t: i64, raw: &Raw) -> Res<String> { Ok(format!("{GUESS}{DATA}{}", data(&[cfg.bundle("base")?], false, t, raw)?.compact())) }
pub(super) fn data(shown: &[&Bundle], shuffled: bool, t: i64, raw: &Raw) -> Res<J> {
    let mut out = obj! {};
    for l in shown.iter().flat_map(|b| &b.lines).filter(|l| l.calc == "fear_greed") { out.set(&l.calc, fear(raw, t)?) }
    for (name, c) in labels(t) {
        let mut a = obj! {};
        for b in shown {
            if b.name == "base" { a = a.merge(cells(b, raw, c, t)?); continue }
            let x = cells(b, raw, c, if shuffled { donor(t)? } else { t })?;
            explained(b, &x)?;
            a.set(&b.name, x);
        }
        out.set(name, a);
    }
    Ok(out)
}
/// Does every cell have the explanation shown to the model? With the period changed but not the explanation, the model would read another value.
fn explained(b: &Bundle, x: &J) -> Res<()> {
    if x.obj().is_empty() { return Err(format!("{}: no cells to show (fear and greed is in base already)", b.name)) }
    let words: Vec<&str> = b.note.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').collect();
    x.obj().iter().map(|(k, _)| k.trim_end_matches("_4h").trim_end_matches("_1d")).find(|k| !words.contains(k)).map_or(Ok(()), |k| Err(format!("{}: the description (note) does not name {k}", b.name)))
}
/// The cells of one bundle (one symbol).
pub fn cells(b: &Bundle, raw: &Raw, c: usize, t: i64) -> Res<J> {
    let mut o = obj! {};
    for l in b.lines.iter().filter(|l| l.calc != "fear_greed") { for (k, x) in line(l, raw, c, t).map_err(|e| format!("{} {} {}: {e}", iso_ms(t), COINS[c], l.calc))? {
        if o.get(&k).is_some() { return Err(format!("{}: the same cell twice {k}", b.name)) }
        o.set(&k, x)
    } }
    Ok(o)
}
/// The value that was out at that time. It changes at midnight, so for 10 minutes after midnight the one of the day before still counts.
fn fear(raw: &Raw, t: i64) -> Res<J> {
    let f = raw.fear.iter().rfind(|x| x.0 + 10 * MIN <= t).filter(|x| t - x.0 <= DAY + 10 * MIN).ok_or_else(|| format!("{}: fear and greed is missing or old", iso_ms(t)))?;
    Ok(obj! {"value" => f.1, "label" => f.2.as_str()})
}

fn num(x: f64, n: usize) -> Res<J> { if x.is_finite() { Ok(round(x, n).into()) } else { Err("the calculation is not a number".into()) } }
/// The last n — a value for one, a list for several.
fn tail(v: &[f64], show: usize, n: usize) -> Res<J> { let l = v[v.len() - show..].iter().map(|x| num(*x, n)).collect::<Res<Vec<_>>>()?; Ok(if show == 1 { l[0].clone() } else { J::Arr(l) }) }
/// Positions of the last n bars closed by t. An error when the bar that should just have closed is missing or there is a gap in the middle.
fn closed(b: &Bars, t: i64, n: usize) -> Res<Range<usize>> {
    let now = t as f64 / 1000.0;
    let z = b.t.partition_point(|x| x + b.tf <= now);
    if z < n { return Err(format!("{n} closed bars are needed, only {z} there")) }
    if b.t[z - 1] + 2.0 * b.tf <= now || b.t[z - n..z].windows(2).any(|w| w[1] - w[0] != b.tf) { return Err(format!("a {}-hour bar is missing", b.tf / 3600.0)) }
    Ok(z - n..z)
}
struct Alone;
impl Feed for Alone { fn bars(&self, s: &str, tf: &str) -> Result<Vec<Bar>, String> { Err(format!("no other bars ({s} {tf}) are read")) } }
/// Values measured while the bars go in one by one.
fn over<A>(b: &Bars, r: Range<usize>, mut f: impl FnMut(&Cx) -> A) -> Vec<A> {
    let mut cx = Cx::new(Sym::new("X", 0.01, 1.0), if b.tf < 86_400.0 { "240" } else { "1D" }, Rc::new(Alone));
    r.map(|i| { cx.next(Bar { t: b.t[i] * 1000.0, o: b.o[i], h: b.h[i], l: b.l[i], c: b.c[i], v: b.v[i] }); f(&cx) }).collect()
}
/// Close of the 1-hour bar that closed at t (ms, on the hour).
pub(super) fn close(b: &Bars, t: i64) -> Res<f64> { let s = t as f64 / 1000.0 - b.tf; let i = b.t.partition_point(|x| *x < s); if b.t.get(i) == Some(&s) { Ok(b.c[i]) } else { Err(format!("no 1-hour bar closed at {}", iso_ms(t))) } }
/// The last line that was out at t. A line counts as out only after its 5 minutes are over. Up to two missing lines are let pass.
fn metric(m: &[Metric], t: i64) -> Res<&Metric> { m[..m.partition_point(|x| x.t + 5 * MIN <= t)].last().filter(|x| t - x.t < 20 * MIN).ok_or_else(|| format!("no open interest and ratio line at {}", iso_ms(t))) }
/// Mean over (t − hours, t]. An error when more than one in ten is missing.
fn mean(m: &[Metric], t: i64, hours: f64, f: impl Fn(&Metric) -> f64) -> Res<f64> {
    let at = |t: i64| m.partition_point(|x| x.t + 5 * MIN <= t);
    let v: Vec<f64> = m[at(t - (hours * HOUR as f64) as i64)..at(t)].iter().map(f).collect();
    if (v.len() as f64) < hours * 12.0 * 0.9 { return Err(format!("only {1} lines in the {hours} hours before {0}", iso_ms(t), v.len())) }
    np::mean(&v).ok_or_else(|| "empty span".into())
}
/// Premium (%) at the time an Upbit bar closed (ms). The exchange rate is the close of a day already over by then.
fn premium(raw: &Raw, k: &Coin, i: usize) -> Res<f64> {
    let t = ((k.krw.t[i] + k.krw.tf) * 1000.0) as i64;
    let fx = raw.fx[..raw.fx.partition_point(|x| (x.0 + 1) * DAY <= t)].last().filter(|x| t - x.0 * DAY <= 6 * DAY && x.1 > 0.0).ok_or_else(|| format!("no exchange rate for {}", iso_ms(t)))?.1;
    Ok(100.0 * (k.krw.c[i] / (close(&k.h1, t)? * fx) - 1.0))
}

fn line(l: &Line, raw: &Raw, c: usize, t: i64) -> Res<Vec<(String, J)>> {
    let (k, p, b) = (&raw.coins[c], &l.period, if l.tf == "1d" { &raw.coins[c].d1 } else { &raw.coins[c].h4 });
    let hour = t.div_euclid(HOUR) * HOUR;
    let key = |s: &str| format!("{s}_{}", l.tf);
    let one = |s: String, x: J| Ok(vec![(s, x)]);
    let warm = || closed(b, t, WARM.max(l.show));
    let per = |v: Vec<(f64, f64)>| v.into_iter().map(|(x, c)| 100.0 * x / c).collect::<Vec<_>>();      // values in units of price become % of the close — so that no absolute price leaks
    match l.calc.as_str() {
        "bars" => {
            let unit = k.h4.c[closed(&k.h4, t, 1)?.start] / 100.0;
            let vol = np::mean(&b.v[closed(b, t, p[0] as usize)?]).filter(|x| *x > 0.0).ok_or("volume 0")?;
            one(key("bars"), J::Arr(closed(b, t, l.show)?.map(|i| Ok(J::Arr([b.o[i] / unit, b.h[i] / unit, b.l[i] / unit, b.c[i] / unit].iter().map(|x| num(*x, 3)).chain([num(b.v[i] / vol, 2)]).collect::<Res<_>>()?))).collect::<Res<_>>()?))
        }
        "funding" => {
            let v = &k.funding[..k.funding.partition_point(|x| x.0 <= t)];
            if v.len() < l.show || v.last().is_none_or(|x| t - x.0 > 8 * HOUR + MIN) { return Err("settled funding is short or old".into()) }
            one("funding_pct".into(), tail(&v.iter().map(|x| 100.0 * x.1).collect::<Vec<_>>(), l.show, 4)?)
        }
        "oi_level" => one(format!("open_interest_vs_avg{}d", p[0]), num(metric(&k.metrics, t)?.oi / mean(&k.metrics, t, 24.0 * p[0], |m| m.oi)?, 3)?),
        "long_short" => one("long_short".into(), num(metric(&k.metrics, t)?.ls, 3)?),
        "ema_gap" => p.iter().map(|n| { let mut e = ta::Ema::default(); Ok((key(&format!("ema{n}_gap_pct")), tail(&per(over(b, warm()?, |x| { let e = e.f(x.b.c, *n); (100.0 * (x.b.c / e - 1.0), 100.0) })), 1, 2)?)) }).collect(),
        "supertrend" => {
            let mut s = ta::Supertrend::default();
            let (line, dir, c) = over(b, warm()?, |x| { let (a, d) = s.f(x, p[1], p[0]); (a, d, x.b.c) }).pop().ok_or("no bar")?;
            Ok(vec![(key("supertrend"), if dir < 0.0 { "up" } else { "down" }.into()), (key("supertrend_gap_pct"), num(100.0 * (c / line - 1.0), 2)?)])
        }
        "adx" => { let mut a = ta::Dmi::default(); one(key(&format!("adx{}", p[0])), tail(&over(b, warm()?, |x| a.f(x, p[0], p[0]).2), l.show, 1)?) }
        "rsi" => { let mut a = ta::Rsi::default(); one(key(&format!("rsi{}", p[0])), tail(&over(b, warm()?, |x| a.f(x.b.c, p[0])), l.show, 1)?) }
        "macd" => { let mut a = ta::Macd::default(); one(key("macd_hist_pct"), tail(&per(over(b, warm()?, |x| (a.f(x.b.c, p[0], p[1], p[2]).2, x.b.c))), l.show, 3)?) }
        "atr" => { let mut a = ta::Atr::default(); one(key(&format!("atr{}_pct", p[0])), tail(&per(over(b, warm()?, |x| (a.f(x, p[0]), x.b.c))), l.show, 2)?) }
        "bollinger" => {
            let mut a = ta::Bb::default();
            let ((mid, up, lo), c) = over(b, warm()?, |x| (a.f(x.b.c, p[0], p[1]), x.b.c)).pop().ok_or("no bar")?;
            Ok(vec![(key("bb_width_pct"), num(100.0 * (up - lo) / mid, 2)?), (key("bb_pos"), num((c - lo) / (up - lo), 3)?)])
        }
        "volume" => { let mut a = ta::Sma::default(); one(key(&format!("volume_vs_avg{}", p[0])), tail(&over(b, warm()?, |x| x.b.v / a.f(x.b.v, p[0])), l.show, 2)?) }
        "oi_change" => one("oi_change_pct".into(), J::Obj(p.iter().map(|h| Ok((format!("{h}h"), num(100.0 * (metric(&k.metrics, t)?.oi / metric(&k.metrics, t - *h as i64 * HOUR)?.oi - 1.0), 2)?))).collect::<Res<_>>()?)),
        "long_short_change" | "taker_change" => {
            let f = |m: &Metric| if l.calc == "taker_change" { m.taker } else { m.ls };
            one(format!("{}_{}h", l.calc, p[0]), num(mean(&k.metrics, t, p[1], f)? - mean(&k.metrics, t - p[0] as i64 * HOUR, p[1], f)?, 3)?)
        }
        "vs_avg" => one("vs_avg_pct".into(), J::Obj(p.iter().map(|d| {
            let r = raw.coins.iter().map(|k| Ok(100.0 * (close(&k.h1, hour)? / close(&k.h1, hour - *d as i64 * DAY)? - 1.0))).collect::<Res<Vec<_>>>()?;
            Ok((format!("{d}d"), num(r[c] - r.iter().sum::<f64>() / r.len() as f64, 2)?))
        }).collect::<Res<_>>()?)),
        "kimp" => {
            let end = |i: usize| ((k.krw.t[i] + k.krw.tf) * 1000.0) as i64;
            let at = |t: i64| k.krw.t.partition_point(|x| ((x + k.krw.tf) * 1000.0) as i64 <= t);
            let (z, a, hours) = (at(t), at(hour - p[0] as i64 * DAY), 24.0 * p[0]);
            if z == 0 || t - end(z - 1) > KRW_OLD || ((z - a) as f64) < hours * 0.9 { return Err("Upbit's 1-hour bars are old or too few".into()) }
            let v = (a..z).map(|i| premium(raw, k, i)).collect::<Res<Vec<_>>>()?;
            let now = v[v.len() - 1];
            Ok(vec![("kimp_pct".into(), num(now, 2)?), (format!("kimp_vs_avg{}d", p[0]), num(now - np::mean(&v).ok_or("empty span")?, 2)?)])
        }
        x => Err(format!("unknown calculation {x}")),
    }
}
