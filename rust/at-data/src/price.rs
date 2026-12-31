//! Price, book, trades, funding, exchange rate, and the bars a chart asks for in passing. All prices of an exchange are fetched once a second (one request however many symbols); the rest is asked only when called for.
use crate::{calendar::DAY_MS, collect::{lock, Svc}, door::Ask, venue::{self, Place}};
use at_runtime::{data::{read_daily, Res}, direct};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

/// A value received longer ago than this is not given
const MAX_AGE_MS: i64 = 10_000;
/// An exchange fetched only on request (prices_on_request) is dropped this long after the last request
const IDLE_MS: i64 = 3_600_000;
/// An answer in which more than half of the prices vanished is not believed for this long — if it goes on, they are really gone
const SHRUNK_MS: i64 = 3_600_000;
/// A daily exchange rate older than this is not used
const FX_FILE_DAYS: i64 = 10;
const FX_KEEP_MS: i64 = 300_000;
const PASS_KEEP_MS: i64 = 10_000;
/// The value when every source has failed. Engines do not decide on it (quotes.rs svc_fx).
const FX_LAST: f64 = 1400.0;
const FX_API: &str = "https://api.exchangerate-api.com/v4/latest/USD";

#[derive(Default)]
pub(crate) struct Prices { got: HashMap<Place, (i64, HashMap<String, (f64, i64)>)>, stat: HashMap<Place, (usize, usize, String)>, asked: HashMap<Place, i64>, fx_told: bool }

/// Why it cannot be given: no such symbol (404 — the caller does not ask the exchange itself) · cannot be fetched now (502)
#[derive(Debug, PartialEq)]
pub enum No { Rejected(String), Upstream(String) }

impl Svc {
    pub fn poll_prices(&self) {
        let now = self.now();
        let asked = |p: Place| lock(&self.px).asked.get(&p).is_some_and(|t| now - t < IDLE_MS);
        let (places, asks): (Vec<_>, Vec<Ask>) = Place::ALL.iter().filter_map(|p| Some((*p, p.exchange()?))).filter(|(p, x)| !x.prices_on_request() || asked(*p))
            .filter_map(|(p, x)| { let (url, read) = x.prices()?; Some(((p, read), Ask { first: true, ..Ask::of(url) })) }).filter(|x| self.door.free(&x.1)).unzip();
        let r = self.door.ask(&asks, 0, |i, v| {
            let (p, read) = places[i];
            let m = read(&v);
            let (n, t, mut px) = (m.len(), self.now(), lock(&self.px));
            let was = px.got.get(&p).filter(|x| t - x.0 < SHRUNK_MS).map_or(0, |x| x.1.len());
            if n == 0 { return (false, Err(format!("odd shape of the last prices {}", v.to_string().chars().take(120).collect::<String>()))) }
            if n * 2 < was { return (false, Err(format!("short answer for the last prices: {was} symbols before, {n} now"))) }      // if it were taken, the symbols left out would become 'no such symbol' (404) and the bot would not even ask the exchange directly
            px.got.insert(p, (t, m));
            (true, Ok(()))
        });
        let mut px = lock(&self.px);
        for ((p, _), r) in places.iter().zip(r) { let s = px.stat.entry(*p).or_default(); match r { Ok(()) => s.0 += 1, Err(e) => { s.1 += 1; s.2 = e } } }
    }
    pub fn run_prices(self: &Arc<Self>, every: Duration) {
        self.every("fetching last prices", every, |s| s.poll_prices());
    }

    fn market<'a>(&self, id: &'a str) -> Result<(Place, &'a str), No> { venue::parse_id(id).filter(|x| x.0.exchange().is_some_and(|e| e.prices().is_some())).ok_or_else(|| No::Rejected("a symbol without last price and order book (only Binance and OKX perpetuals and Upbit KRW)".into())) }

    /// (value, how it came). The kept one if it is under 10 s old, otherwise that one symbol is asked.
    pub fn price(self: &Arc<Self>, id: &str) -> Result<(f64, &'static str), No> {
        let (p, base) = self.market(id)?;
        let now = self.now();
        {
            let mut px = lock(&self.px);
            px.asked.insert(p, now);
            if let Some((_, m)) = px.got.get(&p).filter(|x| now - x.0 <= MAX_AGE_MS) { return m.get(&p.symbol(base)).map(|x| (x.0, "all")).ok_or_else(|| No::Rejected(format!("{} has no {}", p.door(), p.symbol(base)))) }
        }
        self.door.lend(|get| direct::price(get, id)).map(|x| (x, "rest")).map_err(No::Upstream)
    }
    /// The values received lately — registered symbols only.
    pub fn prices(&self) -> Value {
        let ids: std::collections::BTreeSet<String> = self.status().as_array().into_iter().flatten().filter_map(|x| Some(x["inst_id"].as_str()?.to_string())).collect();
        let px = lock(&self.px);
        let one = |id: &String| { let (p, b) = venue::parse_id(id)?; let (recv, m) = px.got.get(&p)?; let x = m.get(&p.symbol(b))?; Some((id.clone(), json!({"px": x.0, "ts": x.1, "recv": recv}))) };
        json!({"prices": ids.iter().filter_map(one).collect::<serde_json::Map<_, _>>(), "watch": px.stat.iter().map(|(p, s)| (p.door().to_string(), json!({"n": s.0, "errors": s.1, "last_error": s.2}))).collect::<serde_json::Map<_, _>>()})
    }

    /// The book now, 20 levels [[price, coins], …] (not remembered)
    pub fn book(self: &Arc<Self>, id: &str, depth: usize) -> Result<Value, No> {
        self.market(id)?;
        let (b, a) = self.door.lend(|get| direct::book(get, id)).map_err(No::Upstream)?;
        let side = |l: Vec<at_core::fill::Level>| l.iter().take(depth).map(|x| json!([x.price, x.size])).collect::<Vec<_>>();
        Ok(json!({"bids": side(b), "asks": side(a)}))
    }
    pub fn trades(&self, id: &str, n: i64) -> Result<Value, No> {
        let (p, base) = self.market(id)?;
        let (url, read) = p.exchange().and_then(|x| x.trades(base, n)).ok_or_else(|| No::Rejected("an exchange that does not give trades".into()))?;
        let lot = self.contracts(p, base).map_err(No::Upstream)?.ok_or_else(|| No::Rejected(format!("{} has no {}", p.door(), p.symbol(base))))?;
        let v = self.door.one(Ask::of(url), 3_000).map_err(No::Upstream)?;
        let t = read(&v, lot).ok_or_else(|| No::Upstream("odd shape of the trades".into()))?;
        Ok(json!({"trades": t.iter().map(|x| json!([x.0, x.1, x.2, if x.3 { "buy" } else { "sell" }])).collect::<Vec<_>>()}))
    }
    /// Settlement history of perpetual funding. An error unless all of it came — nothing is settled on a part.
    pub fn funding(self: &Arc<Self>, id: &str, start: i64, end: i64) -> Result<Value, No> {
        let e = self.door.lend(|get| direct::funding(get, id, start, end)).map_err(No::Upstream)?;
        Ok(json!({"events": e}))
    }

    /// Dollar/won: Naver → exchangerate-api → daily file → 1400 (source = constant). The same value for 5 minutes.
    pub fn fx(self: &Arc<Self>) -> Value {
        let got = self.door.keep("fx", FX_KEEP_MS, || {
            let ok = |r: &f64| direct::won(*r);
            let live = self.door.lend(direct::fx).map(|r| (r, "naver")).or_else(|e| { eprintln!("exchange rate, Naver failed: {e}"); self.door.one(Ask { first: true, ..Ask::of(FX_API.into()) }, 3_000).and_then(|v| v["rates"]["KRW"].as_f64().filter(ok).map(|r| (r, "exchangerate-api")).ok_or_else(|| "odd exchange rate shape".into())) });
            match live { Ok((r, s)) => { lock(&self.px).fx_told = false; return Ok(json!({"rate": r, "source": s})) } Err(e) => eprintln!("exchange rate, second source failed: {e}") }
            let file = self.cfg.fx.as_ref().and_then(|p| read_daily(p).map_err(|e| eprintln!("exchange rate, daily file: {e}")).ok()).and_then(|v| v.last().copied()).filter(|x| ok(&x.1) && self.now().div_euclid(DAY_MS) - x.0 <= FX_FILE_DAYS);
            let (rate, source, why) = match file { Some((d, r)) => (r, "parquet", format!("using the daily value of {} {r:.2}", crate::calendar::iso(d))), None => (FX_LAST, "constant", format!("no daily file or too old → fixed value {FX_LAST} (the engines do not decide on it)")) };
            if !std::mem::replace(&mut lock(&self.px).fx_told, true) { self.send(&[format!("[marketdata] every source of the USD/KRW rate failed — {why}")]) }
            Ok(json!({"rate": rate, "source": source}))
        });
        got.unwrap_or(Value::Null)      // the code above always gives a value
    }

    /// Bars for charts, neither stored nor registered (by time, [ms, open, high, low, close, volume]; the last may still be running). More than the exchange gives at once is fetched backwards page by page.
    pub fn pass_bars(&self, p: Place, base: &str, tf: &str, limit: i64, before: Option<i64>) -> Res<Value> {
        self.door.keep(&format!("pass {p:?} {base} {tf} {limit} {before:?}"), PASS_KEEP_MS, || {
            let x = p.exchange().ok_or_else(|| venue::no_tf(p.door(), tf))?;
            let (mut out, mut to) = (vec![], before);
            while (out.len() as i64) < limit {
                let n = (limit - out.len() as i64).min(x.page());
                let a = Ask::of(venue::chart_url(p, base, tf, to, n)?);
                let v = match self.door.one(Ask { key: format!("pass {}", a.key), ..a }, 5_000) { Ok(v) => v, Err(e) if !out.is_empty() => { eprintln!("{base} {tf} the older part of the chart not received: {e}"); break } Err(e) => return Err(e) };      // without the older part: what came so far
                let mut rows = x.read_bars(&v, true, 0)?;
                rows.retain(|r| to.is_none_or(|t| r.open_time < t));
                let Some(first) = rows.first() else { break };
                let short = (rows.len() as i64) < n;
                to = Some(first.open_time);
                rows.append(&mut out);
                out = rows;
                if short { break }
            }
            Ok(json!({"candles": out.iter().map(|r| json!([r.open_time, r.open, r.high, r.low, r.close, r.base_vol])).collect::<Vec<_>>()}))
        })
    }
    pub fn pass_day(&self, p: Place, base: &str) -> Res<Value> {
        self.door.keep(&format!("day {p:?} {base}"), PASS_KEEP_MS, || {
            let (url, read) = p.exchange().and_then(|x| x.day(base)).ok_or("an exchange that does not give the change of the day")?;
            read(&self.door.one(Ask::of(url), 5_000)?).map(|(px, pct)| json!({"price": px, "chg_pct": pct})).ok_or_else(|| "odd shape of the change of the day".into())
        })
    }
}
