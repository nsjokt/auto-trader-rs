//! Chart indicators — the answer of POST /api/indicators/compute. The bars come with the request. Only the indicators the screen (dashboard/chart_view.js _serverSpecs) asks for.
//! Averages, deviation and N-bar high/low = the at-pine functions the operating engines trade with → chart lines and the bot's judgement use the same formula.
//! The first bars, where there is no value yet, get each indicator's fill value (RSI 50, CCI 0 …). The screen leaves only null empty.
use at_pine::MAX_BACK;
#[cfg(private)]
use crate::private::{bottom, ema, hma, rma, sma, stdev, top};
#[cfg(not(private))]
use public_ind::{bottom, ema, hma, rma, sma, stdev, top};
use serde_json::{json, Map, Value};

/// t = bar start (s). None when a time among them is not a number.
/// v = volume. None if even one is not a number — filled with 0, a wrong OBV, VWAP or MFI would look plausible.
struct Bars { t: Option<Vec<f64>>, h: Vec<f64>, l: Vec<f64>, c: Vec<f64>, v: Option<Vec<f64>> }

// at-pine's highest and lowest count backwards at length 1 and look at the bar before as well. The bot uses that code, so it is caught only here
fn highest(x: &[f64], n: f64) -> Vec<f64> { if n == 1.0 { x.to_vec() } else { top(x, n) } }
fn lowest(x: &[f64], n: f64) -> Vec<f64> { if n == 1.0 { x.to_vec() } else { bottom(x, n) } }

fn zip(a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64) -> Vec<f64> { a.iter().zip(b).map(|(a, b)| f(*a, *b)).collect() }

/// Request {candles: [{t, o, h, l, c, v}], indicators: [{id, type, params}]} → {n_candles, results: {id: {type, params, series} | {error, type}}}.
/// One failing indicator does not stop the others.
pub fn compute(req: &Value) -> Value {
    let rows = req["candles"].as_array().map_or(&[][..], |a| a);
    if rows.is_empty() { return json!({"error": "no candles", "results": {}}) }
    let col = |k: &str| rows.iter().map(|r| r[k].as_f64()).collect::<Option<Vec<_>>>();
    let (Some(h), Some(l), Some(c)) = (col("h"), col("l"), col("c")) else { return json!({"error": "h, l or c of a bar is not a number", "results": {}}) };
    let b = Bars { t: col("t"), h, l, c, v: col("v") };
    let results: Map<String, Value> = req["indicators"].as_array().into_iter().flatten().map(|i| {
        let id = i["id"].as_str().map_or_else(|| i["id"].to_string(), String::from);
        (id, match series(i["type"].as_str().unwrap_or(""), &i["params"], &b) {
            Ok(s) => json!({"type": i["type"], "params": i["params"], "series": s}),
            Err(e) => json!({"error": e, "type": i["type"]}),
        })
    }).collect();
    json!({"n_candles": rows.len(), "results": results})
}

/// The last values of the indicators written on the LLM judgement screen. A bar = [s, open, high, low, close]. null = unknown because there are fewer bars than the warm-up needs.
pub fn last_values(bars: &[[f64; 5]]) -> Result<Value, String> {
    let n = bars.len();
    let col = |i: usize, sign: f64| bars.iter().map(|b| sign * b[i]).collect::<Vec<_>>();
    let b = Bars { t: None, h: col(2, 1.0), l: col(3, 1.0), c: col(4, 1.0), v: None };
    let at = |b: &Bars, need: usize, kind: &str, p: Value, k: &str| -> Result<Option<f64>, String> {
        if n < need { return Ok(None) }
        series(kind, &p, b)?[k][n - 1].as_f64().map(Some).ok_or_else(|| format!("{kind} calculation did not work"))
    };
    let of_close = |x: Option<f64>, f: fn(f64, f64) -> f64| x.map(|x| super::round(100.0 * f(b.c[n - 1], x), 2));
    let ema = |k: usize| at(&b, k, "ma", json!({"period": k, "ma_type": "EMA"}), "value").map(|e| of_close(e, |c, e| c / e - 1.0));
    // Supertrend starts with the first bar set to 'down'. Only when the answer agrees with that of bars turned upside down (= started as 'up') do the bars themselves give the direction (otherwise unset)
    let above = |b: &Bars| at(b, 10, "supertrend", json!({"period": 10, "multiplier": 3}), "value").map(|s| s.map(|s| b.c[n - 1] > s));
    let (up, down) = (above(&b)?, above(&Bars { t: None, h: col(3, -1.0), l: col(2, -1.0), c: col(4, -1.0), v: None })?);
    Ok(json!({"rsi": at(&b, 15, "rsi", json!({"period": 14}), "value")?.map(|x| super::round(x, 1)), "macd_hist": at(&b, 34, "macd", json!({"fast": 12, "slow": 26, "signal": 9}), "hist")?,
        "atr_pct": of_close(at(&b, 14, "atr", json!({"period": 14}), "value")?, |c, a| a / c), "ema20_pct": ema(20)?, "ema50_pct": ema(50)?,
        "supertrend": match (up, down) { (Some(true), Some(false)) => Some("up"), (Some(false), Some(true)) => Some("down"), (Some(_), Some(_)) => Some("unset"), _ => None }}))
}

fn series(kind: &str, p: &Value, b: &Bars) -> Result<Value, String> {
    // screen settings saved long ago may hold numbers as text
    let num = |k: &str| p[k].as_f64().or_else(|| p[k].as_str()?.trim().parse().ok()).filter(|x| x.is_finite()).ok_or_else(|| format!("{k} is not a number: {}", p[k]));
    let len = |k: &str| num(k).map(f64::trunc).and_then(|x| if (1.0..=MAX_BACK as f64).contains(&x) { Ok(x) } else { Err(format!("{k} is 1~{MAX_BACK}: {x}")) });
    let vol = || b.v.as_ref().ok_or("the volume of a bar is not a number");
    Ok(match kind {
        "ma" => {
            let n = len("period")?;
            json!({"value": match p["ma_type"].as_str() { Some("HMA") => hma(&b.c, n), Some("EMA") => ema(&b.c, n), Some("SMA") => sma(&b.c, n), _ => return Err(format!("unknown kind of average: {}", p["ma_type"])) }})
        }
        "macd" => {
            let line = zip(&ema(&b.c, len("fast")?), &ema(&b.c, len("slow")?), |f, s| f - s);
            let sig = ema(&line, len("signal")?);
            json!({"hist": zip(&line, &sig, |m, s| m - s), "macd": line, "signal": sig})
        }
        "bb" => {
            let (n, k) = (len("period")?, num("std")?);
            let (mid, sd) = (sma(&b.c, n), stdev(&b.c, n));
            json!({"upper": zip(&mid, &sd, |m, s| m + k * s), "lower": zip(&mid, &sd, |m, s| m - k * s), "middle": mid})
        }
        "dc" => { let n = len("period")?; json!({"upper": highest(&b.h, n), "lower": lowest(&b.l, n)}) }
        "rsi" => {
            let n = len("period")?;
            let ch: Vec<f64> = b.c.windows(2).map(|w| w[1] - w[0]).collect();
            let side = |s: f64| rma(&ch.iter().map(|x| (s * x).max(0.0)).collect::<Vec<_>>(), n);
            let (up, dn) = (side(1.0), side(-1.0));      // [i − 1] = the mean up to bar i. There is one change fewer than bars
            json!({"value": (0..b.c.len()).map(|i| if i < n as usize { 50.0 } else if dn[i - 1] == 0.0 { 100.0 } else { 100.0 - 100.0 / (1.0 + up[i - 1] / dn[i - 1]) }).collect::<Vec<_>>()})
        }
        "stoch" => {
            let (n, smooth, d) = (len("k")?, len("smooth")?, len("d")?);
            let avg = |x: &[f64], n: f64| sma(x, n).iter().enumerate().map(|(i, v)| if i + 1 < n as usize { 50.0 } else { *v }).collect::<Vec<_>>();
            let k = avg(&place(b, n).iter().map(|x| x.map_or(50.0, |x| 100.0 * x)).collect::<Vec<_>>(), smooth);
            json!({"d": avg(&k, d), "k": k})
        }
        "willr" => json!({"value": place(b, len("period")?).iter().map(|x| x.map_or(-50.0, |x| 100.0 * x - 100.0)).collect::<Vec<_>>()}),
        "cci" => {
            let (n, tp) = (len("period")? as usize, typical(b));
            json!({"value": (0..tp.len()).map(|i| {
                if i + 1 < n { return 0.0 }
                let w = &tp[i + 1 - n..=i];
                if w.iter().all(|x| *x == w[0]) { return 0.0 }      // dividing by the leftovers of a rounded mean would give ±66.7
                let m = w.iter().sum::<f64>() / n as f64;
                (tp[i] - m) / (0.015 * w.iter().map(|x| (x - m).abs()).sum::<f64>() / n as f64)
            }).collect::<Vec<_>>()})
        }
        "atr" => json!({"value": rma(&true_range(b), len("period")?)}),
        "xrange" => { let (fcst, real) = expected_range(b); json!({"fcst": fcst, "real": real}) }
        "obv" => {
            let (mut s, vol) = (0.0, vol()?);
            json!({"value": (0..b.c.len()).map(|i| {
                s += if i == 0 || b.c[i] > b.c[i - 1] { vol[i] } else if b.c[i] < b.c[i - 1] { -vol[i] } else { 0.0 };
                s
            }).collect::<Vec<_>>()})
        }
        "vwap" => {
            let (n, tp, vol) = (len("period")? as usize, typical(b), vol()?);
            json!({"value": (0..tp.len()).map(|i| {
                let w = (i + 1).saturating_sub(n)..=i;
                let v: f64 = vol[w.clone()].iter().sum();
                if v > 0.0 { w.map(|j| tp[j] * vol[j]).sum::<f64>() / v } else { tp[i] }
            }).collect::<Vec<_>>()})
        }
        "mfi" => {
            let (n, tp, vol) = (len("period")? as usize, typical(b), vol()?);
            json!({"value": (0..tp.len()).map(|i| {
                if i < n { return 50.0 }
                let (mut up, mut dn) = (0.0, 0.0);
                for k in i + 1 - n..=i { if tp[k] > tp[k - 1] { up += tp[k] * vol[k] } else if tp[k] < tp[k - 1] { dn += tp[k] * vol[k] } }
                if dn == 0.0 { 100.0 } else { 100.0 - 100.0 / (1.0 + up / dn) }
            }).collect::<Vec<_>>()})
        }
        "psar" => json!({"value": sar(b, num("start")?, num("inc")?, num("max")?)}),
        "adx" => { let [adx, pdi, ndi] = adx(b, len("period")?); json!({"adx": adx, "pdi": pdi, "ndi": ndi}) }
        "supertrend" => json!({"value": supertrend(b, len("period")?, num("multiplier")?)}),
        _ => return Err(format!("unknown indicator: {kind}")),
    })
}

/// Where the close lies between the low and high of the last n bars (0–1). None with too few bars or no range.
fn place(b: &Bars, n: f64) -> Vec<Option<f64>> {
    let (hi, lo) = (highest(&b.h, n), lowest(&b.l, n));
    (0..b.c.len()).map(|i| (i + 1 >= n as usize && hi[i] > lo[i]).then(|| (b.c[i] - lo[i]) / (hi[i] - lo[i]))).collect()
}

fn typical(b: &Bars) -> Vec<f64> { (0..b.c.len()).map(|i| (b.h[i] + b.l[i] + b.c[i]) / 3.0).collect() }

/// True range (Wilder). The first bar has no close before it, so high − low.
fn true_range(b: &Bars) -> Vec<f64> {
    (0..b.c.len()).map(|i| {
        let r = b.h[i] - b.l[i];
        if i == 0 { r } else { r.max((b.h[i] - b.c[i - 1]).abs()).max((b.l[i] - b.c[i - 1]).abs()) }
    }).collect()
}

/// Coefficients of the expected range (M99 — docs/2026-12-25-m99-indicators-result.md). Only on 2h bars of coins did it hit the next bar's range better than ATR(14). Not used for other intervals or stocks.
/// shortcut: fixed coefficients (Binance spot BTC, ETH, SOL up to 2026-11), fit them again every 1–2 years (data and formula in bt_m99_indicators.py of the archive branch)
const XR_STEP: f64 = 7200.0;
const XR_COEF: [f64; 4] = [-0.0302, 0.3109, 0.4435, 0.2324];      // intercept · ln of the last bar's range · ln of the 12-bar mean · ln of the 84-bar mean
const XR_HOUR: [f64; 12] = [0.0, -0.2449, -0.2861, -0.2149, -0.1406, -0.2161, 0.0521, 0.1319, -0.0404, -0.1441, -0.1106, -0.1371];      // start hour 0, 2, … 22 (UTC)

/// (range % that could be told before the bar opened, real range %). Range = max(high, last close) ÷ min(low, last close) − 1. None unless the 84 bars before follow each other every 2 hours.
fn expected_range(b: &Bars) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    let n = b.c.len();
    let (mut fcst, mut real, mut w, mut run) = (vec![None; n], vec![None; n], vec![0.0; n], 0);      // run = how many ranges in a row, without a break, up to here
    let Some(t) = &b.t else { return (fcst, real) };
    for i in 1..n {
        if t[i] - t[i - 1] == XR_STEP && t[i] % XR_STEP == 0.0 {
            if run >= 84 {
                let ln = |k: usize| (w[i - k..i].iter().sum::<f64>() / k as f64).ln();
                fcst[i] = Some(100.0 * (XR_COEF[0] + XR_COEF[1] * ln(1) + XR_COEF[2] * ln(12) + XR_COEF[3] * ln(84) + XR_HOUR[(t[i] / XR_STEP) as usize % 12]).exp());
            }
            let (hi, lo) = (b.h[i].max(b.c[i - 1]), b.l[i].min(b.c[i - 1]));
            if lo > 0.0 {
                w[i] = hi / lo - 1.0;
                real[i] = Some(100.0 * w[i]);
            }
        }
        run = if w[i] > 0.0 { run + 1 } else { 0 };
    }
    (fcst, real)
}

/// Parabolic SAR — the variant an operating engine uses (#387, do not change): the standard pushes back to the lows of the two bars before, this one to the low of **the present bar**.
/// So the low never breaks through the line and, unlike the standard, it does not flip — the line always stays below the lows.
fn sar(b: &Bars, start: f64, inc: f64, max: f64) -> Vec<f64> {
    let (mut ep, mut af, mut out) = (b.h[0], start, vec![b.l[0]]);
    for i in 1..b.c.len() {
        let s = out[i - 1];
        out.push((s + af * (ep - s)).min(b.l[i - 1]).min(b.l[i]));
        if b.h[i] > ep { (ep, af) = (b.h[i], (af + inc).min(max)) }
    }
    out
}

/// [ADX, +DI, −DI] (Wilder). All 0 with fewer bars than twice the period.
fn adx(b: &Bars, n: f64) -> [Vec<f64>; 3] {
    let m = b.c.len();
    if m < 2 * n as usize { return [vec![0.0; m], vec![0.0; m], vec![0.0; m]] }
    let (mut tr, mut up, mut dn) = (true_range(b), vec![0.0; m], vec![0.0; m]);
    tr[0] = 0.0;      // the first bar has no directional movement → it is left out of the denominator too (the same formula as the engine)
    for i in 1..m {
        let (u, d) = (b.h[i] - b.h[i - 1], b.l[i - 1] - b.l[i]);
        if u > d && u > 0.0 { up[i] = u } else if d > u && d > 0.0 { dn[i] = d }
    }
    let tr = rma(&tr, n);
    let di = |x: &[f64]| zip(&rma(x, n), &tr, |x, t| if t > 0.0 { 100.0 * (x / t) } else { 0.0 });
    let (p, q) = (di(&up), di(&dn));
    [rma(&zip(&p, &q, |p, q| if p + q > 0.0 { 100.0 * (p - q).abs() / (p + q) } else { 0.0 }), n), p, q]
}

/// Supertrend (TradingView's formula — the direction is known from whether the last value was the upper band). The first bar starts on the upper band.
fn supertrend(b: &Bars, n: f64, k: f64) -> Vec<f64> {
    let atr = rma(&true_range(b), n);
    let (mut hi, mut lo, mut out) = (0.0, 0.0, vec![]);
    for i in 0..b.c.len() {
        let mid = (b.h[i] + b.l[i]) / 2.0;
        let (u, d, c) = (mid + k * atr[i], mid - k * atr[i], b.c[i]);
        if i == 0 { (hi, lo) = (u, d); out.push(u); continue }
        let (was_hi, pc) = (out[i - 1] == hi, b.c[i - 1]);
        if u < hi || pc > hi { hi = u }
        if d > lo || pc < lo { lo = d }
        let up = if was_hi { c > hi } else { c >= lo };
        out.push(if up { lo } else { hi });
    }
    out
}

/// Without the private part (M107.2): the same lines from at-pine's ta (Pine's own ta.* meaning). Lengths are checked by `series` (1..=MAX_BACK, inside ta's limit).
#[cfg(not(private))]
mod public_ind {
    use at_pine::ta;
    fn run<T: Default>(x: &[f64], mut f: impl FnMut(&mut T, f64, f64) -> f64) -> Vec<f64> { let mut t = T::default(); x.iter().enumerate().map(|(i, &v)| f(&mut t, v, i as f64)).collect() }
    pub(super) fn sma(x: &[f64], n: f64) -> Vec<f64> { run(x, |t: &mut ta::Sma, v, _| t.f(v, n)) }
    pub(super) fn ema(x: &[f64], n: f64) -> Vec<f64> { run(x, |t: &mut ta::Ema, v, _| t.f(v, n)) }
    pub(super) fn hma(x: &[f64], n: f64) -> Vec<f64> { run(x, |t: &mut ta::Hma, v, _| t.f(v, n)) }
    pub(super) fn rma(x: &[f64], n: f64) -> Vec<f64> { run(x, |t: &mut ta::Rma, v, _| t.f(v, n)) }
    pub(super) fn stdev(x: &[f64], n: f64) -> Vec<f64> { run(x, |t: &mut ta::Stdev, v, _| t.f(v, n, true)) }
    pub(super) fn top(x: &[f64], n: f64) -> Vec<f64> { run(x, |t: &mut ta::Ext, v, i| t.f(v, n, 1.0, i)) }
    pub(super) fn bottom(x: &[f64], n: f64) -> Vec<f64> { run(x, |t: &mut ta::Ext, v, i| t.f(v, n, -1.0, i)) }
}
