//! 차트 지표 — POST /api/indicators/compute 의 답. 봉은 요청에 들어 있다. 화면(dashboard/chart_view.js _serverSpecs)이 부르는 지표만 있다.
//! Averages, deviation and N-bar high/low = the at-pine functions the operating engines trade with → chart lines and the bot's judgement use the same formula.
//! 값이 아직 없는 앞쪽 봉은 지표마다 정해진 채움 값(RSI 50 · CCI 0 …)이다. 화면은 null 만 빈칸으로 그린다.
use at_pine::MAX_BACK;
#[cfg(private)]
use crate::private::{bottom, ema, hma, rma, sma, stdev, top};
#[cfg(not(private))]
use public_ind::{bottom, ema, hma, rma, sma, stdev, top};
use serde_json::{json, Map, Value};

/// t = 봉 시작(초). 숫자가 아닌 시각이 섞였으면 None.
/// v = 거래량. 하나라도 숫자가 아니면 None — 0 으로 채우면 틀린 OBV·VWAP·MFI 가 그럴듯하게 나온다.
struct Bars { t: Option<Vec<f64>>, h: Vec<f64>, l: Vec<f64>, c: Vec<f64>, v: Option<Vec<f64>> }

// at-pine 의 최고·최저는 길이 1 에서 거꾸로 세어 앞 봉까지 본다. 봇이 쓰는 코드라 여기서만 거른다
fn highest(x: &[f64], n: f64) -> Vec<f64> { if n == 1.0 { x.to_vec() } else { top(x, n) } }
fn lowest(x: &[f64], n: f64) -> Vec<f64> { if n == 1.0 { x.to_vec() } else { bottom(x, n) } }

fn zip(a: &[f64], b: &[f64], f: impl Fn(f64, f64) -> f64) -> Vec<f64> { a.iter().zip(b).map(|(a, b)| f(*a, *b)).collect() }

/// 요청 {candles: [{t, o, h, l, c, v}], indicators: [{id, type, params}]} → {n_candles, results: {id: {type, params, series} | {error, type}}}.
/// 지표 하나가 실패해도 나머지는 계산한다.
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

/// LLM 판단 화면이 적는 지표의 마지막 값. 봉 = [초, 시, 고, 저, 종]. null = 봉이 준비 구간보다 적어 모르는 값.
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
    // Supertrend 는 첫 봉을 '하락'으로 놓고 시작한다. 위아래를 뒤집은 봉(= '상승'으로 놓고 시작)과 답이 맞을 때만 봉이 정한 방향이다(다르면 unset)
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
            let (up, dn) = (side(1.0), side(-1.0));      // [i − 1] = i 봉까지의 평균. 변화는 봉보다 하나 적다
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
                if w.iter().all(|x| *x == w[0]) { return 0.0 }      // 평균을 반올림한 찌꺼기를 나누면 ±66.7 이 나온다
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

/// 최근 n 봉의 최저~최고 사이에서 종가의 자리(0~1). 봉이 모자라거나 폭이 0 이면 None.
fn place(b: &Bars, n: f64) -> Vec<Option<f64>> {
    let (hi, lo) = (highest(&b.h, n), lowest(&b.l, n));
    (0..b.c.len()).map(|i| (i + 1 >= n as usize && hi[i] > lo[i]).then(|| (b.c[i] - lo[i]) / (hi[i] - lo[i]))).collect()
}

fn typical(b: &Bars) -> Vec<f64> { (0..b.c.len()).map(|i| (b.h[i] + b.l[i] + b.c[i]) / 3.0).collect() }

/// 참 범위(Wilder). 첫 봉은 앞 종가가 없어 고가 − 저가.
fn true_range(b: &Bars) -> Vec<f64> {
    (0..b.c.len()).map(|i| {
        let r = b.h[i] - b.l[i];
        if i == 0 { r } else { r.max((b.h[i] - b.c[i - 1]).abs()).max((b.l[i] - b.c[i - 1]).abs()) }
    }).collect()
}

/// 예상 변동 폭의 계수(M99 — docs/2026-12-25-m99-indicators-result.md). 코인 2시간봉에서만 ATR(14)보다 다음 봉의 폭을 잘 맞혔다. 다른 주기·주식에는 쓰지 않는다.
/// shortcut: 고정 계수(바이낸스 현물 BTC·ETH·SOL, 2026-11 까지), 1~2년에 한 번 다시 맞춘다(scripts/candidate_bt/bt_m99_indicators.py 의 자료·식)
const XR_STEP: f64 = 7200.0;
const XR_COEF: [f64; 4] = [-0.0302, 0.3109, 0.4435, 0.2324];      // 절편 · ln 앞 봉의 폭 · ln 12봉 평균 · ln 84봉 평균
const XR_HOUR: [f64; 12] = [0.0, -0.2449, -0.2861, -0.2149, -0.1406, -0.2161, 0.0521, 0.1319, -0.0404, -0.1441, -0.1106, -0.1371];      // 시작 시각 0·2·…·22시(UTC)

/// (그 봉이 열리기 전에 말할 수 있던 폭 %, 실제 폭 %). 폭 = max(고가, 앞 종가) ÷ min(저가, 앞 종가) − 1. 앞 84봉이 2시간 간격으로 이어지지 않으면 None.
fn expected_range(b: &Bars) -> (Vec<Option<f64>>, Vec<Option<f64>>) {
    let n = b.c.len();
    let (mut fcst, mut real, mut w, mut run) = (vec![None; n], vec![None; n], vec![0.0; n], 0);      // run = 여기까지 끊기지 않고 이어진 폭의 수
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

/// Parabolic SAR — the variant an operating engine uses (#387, do not change): 표준은 앞 두 봉의 저가까지 되밀지만 이것은 **지금 봉**의 저가까지 되민다.
/// 그래서 저가가 선을 뚫는 일이 없고, 표준과 달리 뒤집히지 않는다 — 선은 늘 저가 아래에 있다.
fn sar(b: &Bars, start: f64, inc: f64, max: f64) -> Vec<f64> {
    let (mut ep, mut af, mut out) = (b.h[0], start, vec![b.l[0]]);
    for i in 1..b.c.len() {
        let s = out[i - 1];
        out.push((s + af * (ep - s)).min(b.l[i - 1]).min(b.l[i]));
        if b.h[i] > ep { (ep, af) = (b.h[i], (af + inc).min(max)) }
    }
    out
}

/// [ADX, +DI, −DI] (Wilder). 봉이 기간의 두 배보다 적으면 모두 0.
fn adx(b: &Bars, n: f64) -> [Vec<f64>; 3] {
    let m = b.c.len();
    if m < 2 * n as usize { return [vec![0.0; m], vec![0.0; m], vec![0.0; m]] }
    let (mut tr, mut up, mut dn) = (true_range(b), vec![0.0; m], vec![0.0; m]);
    tr[0] = 0.0;      // 첫 봉은 방향 이동이 없다 → 분모에서도 뺀다(the same formula as the engine)
    for i in 1..m {
        let (u, d) = (b.h[i] - b.h[i - 1], b.l[i - 1] - b.l[i]);
        if u > d && u > 0.0 { up[i] = u } else if d > u && d > 0.0 { dn[i] = d }
    }
    let tr = rma(&tr, n);
    let di = |x: &[f64]| zip(&rma(x, n), &tr, |x, t| if t > 0.0 { 100.0 * (x / t) } else { 0.0 });
    let (p, q) = (di(&up), di(&dn));
    [rma(&zip(&p, &q, |p, q| if p + q > 0.0 { 100.0 * (p - q).abs() / (p + q) } else { 0.0 }), n), p, q]
}

/// Supertrend(TradingView 공식 — 앞 값이 위 띠였는지로 방향을 안다). 첫 봉은 위 띠에서 시작한다.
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
