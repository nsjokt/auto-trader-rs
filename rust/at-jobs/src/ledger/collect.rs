//! Data for the judgement (coins) — public addresses only, nothing after the snapshot time. A source that fails is written to `errors` and left empty (no workaround). Same values as the old Python collect.py.
use super::book::{bar_j, Bar, M};
use super::js::{self, J};
use super::xml;
use crate::{obj, Res};
use at_runtime::replay::iso_utc;
use std::process::Command;

pub const COINS: [&str; 3] = ["BTC", "ETH", "SOL"];
pub const FAPI: &str = "https://fapi.binance.com";
const FEEDS: [&str; 3] = ["https://cointelegraph.com/rss", "https://www.coindesk.com/arc/outboundfeeds/rss/", "https://decrypt.co/feed"];
const HOUR: i64 = 3_600_000;

/// One fetch: the body, or an error text (in the form Python left).
pub type Fetch<'a> = &'a dyn Fn(&str) -> Res<Vec<u8>>;
/// Follows redirects; anything but a 2xx is an error. Broken off after 20 s of silence.
pub fn http_get(url: &str) -> Res<Vec<u8>> {
    let o = Command::new("curl").args(["-q", "-sS", "-g", "-L", "--max-redirs", "10", "--proto", "=http,https", "--connect-timeout", "20", "--speed-limit", "1", "--speed-time", "20", "-m", "120", "--max-filesize", "33554432", "-A", "live-judge-research/1.0", "-w", "%{stderr}\n%{http_code}", "--", url])
        .output().map_err(|e| format!("curl: {e}"))?;
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    let (say, code) = err.rsplit_once('\n').unwrap_or(("", &err));
    if o.status.code() == Some(28) { return Err("TimeoutError('The read operation timed out')".into()) }
    if !o.status.success() { return Err(format!("URLError('{}')", say.trim())) }
    if !code.starts_with('2') { return Err(format!("<HTTPError {code}>")) }
    Ok(o.stdout)
}
pub fn text(b: Vec<u8>) -> Res<String> { String::from_utf8(b).map_err(|e| e.to_string()) }
pub fn cut(s: &str, n: usize) -> String { s.chars().take(n).collect() }
/// Fetches JSON. An exchange's refusal ({"code", "msg"}) is an error even with status 200.
pub fn ask(get: Fetch, url: &str) -> Res<J> {
    let v = js::parse(&text(get(url)?)?)?;
    if v.get("code").is_some() && v.get("msg").is_some() { Err(format!("거절 {}", cut(&v.dumps(), 200))) } else { Ok(v) }
}

/// Exchange bars → [start ms, open, high, low, close, volume].
fn bars(rows: &J) -> Res<Vec<Bar>> {
    rows.arr().iter().map(|r| {
        let v = r.arr();
        let mut b = [0.0; 5];
        for (i, x) in b.iter_mut().enumerate() { *x = v.get(i + 1).ok_or("봉 모양")?.float()? }
        Ok((v.first().and_then(J::i).ok_or("봉 시각")?, b))
    }).collect()
}
fn tail(b: Vec<J>, n: usize) -> J { J::Arr(b[b.len().saturating_sub(n)..].to_vec()) }

/// News feeds: up to `limit` items of the 24 hours before the judgement, newest first. (list, errors per source)
pub fn news(asof_us: i64, get: Fetch, feeds: &[String], limit: usize) -> (J, J) {
    let (mut items, mut errs) = (vec![], obj! {});
    for url in feeds {
        let host = url.split('/').nth(2).unwrap_or("");
        match get(url).and_then(|b| xml::items(&b)) {
            Err(e) => errs.set(&format!("rss:{host}"), cut(&e, 200)),
            Ok(v) => for it in v {
                let Some(t) = it.date.as_deref().and_then(xml::mail_date).map(|t| t * 1_000_000) else { continue };      // an item without a date may be from after the judgement
                if (asof_us - 24 * HOUR * 1000..=asof_us).contains(&t) { items.push((iso_utc(t), host.to_string(), strip(it.title.as_deref().unwrap_or("")).to_string())) }
            },
        }
    }
    items.sort_by(|a, b| b.0.cmp(&a.0));
    items.truncate(limit);
    (J::Arr(items.into_iter().map(|(t, s, title)| obj! {"source" => s, "title" => title, "published" => t}).collect()), errs)
}
pub fn strip(s: &str) -> &str { s.trim_matches(ws) }
/// Characters Python counts as blank.
pub fn ws(c: char) -> bool { c.is_whitespace() || ('\x1c'..='\x1f').contains(&c) }

pub fn collect(asof_us: i64, get: Fetch, clock: &dyn Fn() -> i64) -> Res<J> {
    let asof = super::ms(asof_us);
    let (mut errors, mut market, mut fetched) = (obj! {}, obj! {}, obj! {});
    let mut j = |key: String, url: String| {
        fetched.set(&key, iso_ms(clock()));      // when the request started — for the record only, not in the prompt
        let v = ask(get, &url).map_err(|e| errors.set(&key, cut(&e, 200))).ok()?;      // the reason stays in errors and the value becomes empty
        if !v.truthy() { eprintln!("{key}: empty answer"); return None }      // not put into errors — the text the model sees would differ from the old ledger
        Some(v)
    };
    for c in COINS {
        let mut k = |name: &str, iv: &str| j(format!("{c}:{name}"), format!("{FAPI}/fapi/v1/klines?symbol={c}USDT&interval={iv}&limit=32&endTime={asof}"));
        let (k4, k1) = (k("4h", "4h"), k("1d", "1d"));
        let closed = |r: Option<J>, step: i64| -> Res<J> { Ok(tail(bars(&r.unwrap_or(J::Null))?.iter().filter(|b| b.0 + step <= asof).map(bar_j).collect(), 30)) };
        let pi = j(format!("{c}:funding"), format!("{FAPI}/fapi/v1/premiumIndex?symbol={c}USDT"));
        let oi = j(format!("{c}:oi"), format!("{FAPI}/fapi/v1/openInterest?symbol={c}USDT"));
        let ls = j(format!("{c}:long_short"), format!("{FAPI}/futures/data/globalLongShortAccountRatio?symbol={c}USDT&period=4h&limit=1&endTime={asof}"));
        let one = |x: Option<&J>, k: &str| x.map(|x| x.get(k).ok_or_else(|| format!("{c}: {k} 없음"))?.float()).transpose();
        market.set(c, obj! {"bars_4h" => closed(k4, 4 * HOUR)?, "bars_1d" => closed(k1, 24 * HOUR)?, "funding" => one(pi.as_ref(), "lastFundingRate")?, "oi" => one(oi.as_ref(), "openInterest")?, "long_short" => one(ls.as_ref().and_then(|x| x.arr().last()), "longShortRatio")?});
    }
    let fg = j("fear_greed".into(), "https://api.alternative.me/fng/?limit=1".into());
    let fear_greed = fg.map(|f| -> Res<J> {
        let d = f.get("data").and_then(|d| d.arr().first()).ok_or("공포탐욕 모양")?;
        Ok(obj! {"value" => d.get("value").ok_or("공포탐욕 모양")?.float()? as i64, "label" => d.get("value_classification").cloned().ok_or("공포탐욕 모양")?})
    }).transpose()?;
    let (news, nerr) = news(asof_us, get, &FEEDS.map(String::from), 40);
    Ok(obj! {"asof" => iso_utc(asof_us), "market" => market, "fear_greed" => fear_greed, "news" => news, "errors" => errors.merge(nerr), "fetched_at" => fetched})
}
/// isoformat(timespec="milliseconds")
fn iso_ms(us: i64) -> String { format!("{}.{:03}+00:00", &iso_utc(us.div_euclid(1_000_000) * 1_000_000)[..19], us.rem_euclid(1_000_000) / 1000) }

/// 1m bars of [start, end).
pub fn minute_bars(get: Fetch, coin: &str, start: i64, end: i64) -> Res<Vec<Bar>> {
    let (mut out, mut s) = (vec![], start);
    while s < end {
        let mut rows = bars(&ask(get, &format!("{FAPI}/fapi/v1/klines?symbol={coin}USDT&interval=1m&limit=1500&startTime={s}&endTime={end}"))?)?;
        rows.retain(|b| b.0 < end);
        let Some(last) = rows.last() else { break };
        s = last.0 + M;
        out.extend(rows);
    }
    Ok(out)
}
/// Sum of the funding rates settled in (start, end] (the part a long paid).
pub fn funding_sum(get: Fetch, coin: &str, start: i64, end: i64) -> Res<f64> {
    let v = ask(get, &format!("{FAPI}/fapi/v1/fundingRate?symbol={coin}USDT&startTime={}&endTime={end}&limit=1000", start + 1))?;
    let want = (end - M - 1).div_euclid(8 * HOUR) - start.div_euclid(8 * HOUR);      // settled at least every 8 hours. One right at the end may not be there yet (before 12-27 it allowed 5 minutes, and missing settlements of the 00, 08 and 16 h cycles were written as 0)
    if (v.arr().len() as i64) < want { return Err(format!("{coin} 펀딩: {want}번 있어야 하는데 {}번만 옴", v.arr().len())) }      // the caller writes it as funding_missing
    v.arr().iter().try_fold(0.0, |a, r| Ok(a + r.get("fundingRate").ok_or("펀딩 모양")?.float()?))
}
