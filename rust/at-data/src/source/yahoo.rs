//! Yahoo: one answer = all daily bars of a symbol with its dividends and splits. Prices are in today's shares, the adjusted close is without the dividends too.
use super::*;
use crate::equity::Day;

/// The price columns inside one result of the answer (JSON pointers): open, high, low, close, adjusted close, volume.
pub const COLUMNS: [&str; 6] = ["/indicators/quote/0/open", "/indicators/quote/0/high", "/indicators/quote/0/low", "/indicators/quote/0/close", "/indicators/adjclose/0/adjclose", "/indicators/quote/0/volume"];

pub struct Yahoo;
impl Source for Yahoo {
    fn mark(&self) -> &'static str { "yahoo_raw" }
    /// Always the whole history: adjusted prices change all the way back with every dividend — joining only the recent part would leave a false drop the size of the dividend at the seam.
    fn url(&self, sym: &str, now_ms: i64) -> Res<String> {
        if sym.is_empty() || !sym.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') { return Err(format!("odd symbol name: {sym:?}")) }
        Ok(format!("https://query1.finance.yahoo.com/v8/finance/chart/{sym}?period1=0&period2={}&interval=1d&includePrePost=false&events=div%2Csplits", now_ms / 1000))
    }
    fn read(&self, s: &dyn Stocks, base: &str, v: &Value) -> Res<Daily> {
        let sym = s.symbol(base);
        let bad = |w: &str| format!("{sym} answer of Yahoo: {w}");
        if !v["chart"]["error"].is_null() { return Err(bad(&v["chart"]["error"].to_string())) }
        let r = &v["chart"]["result"][0];
        let m = &r["meta"];
        if m["symbol"] != sym || m["dataGranularity"] != "1d" || m["exchangeTimezoneName"] != s.zone() { return Err(bad(&format!("another symbol, or not daily bars of {}: {} {} {}", s.country(), m["symbol"], m["dataGranularity"], m["exchangeTimezoneName"]))) }
        if m["currency"].as_str().is_some_and(|c| c != s.currency()) { return Err(bad(&format!("the currency is not {}: {}", s.currency(), m["currency"]))) }
        let list = |x: &Value, k: &str| x.as_array().cloned().ok_or_else(|| bad(&format!("no {k}")));
        let t = list(&r["timestamp"], "timestamp")?;
        let cols = COLUMNS.map(|p| list(r.pointer(p).unwrap_or(&Value::Null), "price column"));      // an answer without adjusted closes is not read as raw prices
        let [o, h, l, c, a, vol] = cols;
        let (o, h, l, c, a, vol) = (o?, h?, l?, c?, a?, vol?);
        if [&o, &h, &l, &c, &a, &vol].iter().any(|x| x.len() != t.len()) { return Err(bad("the columns differ in length")) }
        let f = |x: &Value| x.as_f64().unwrap_or(f64::NAN);      // Yahoo gives null for a missing value
        let day = |x: &Value| x.as_i64().map(|t| s.calendar().day_of(t * 1000)).ok_or_else(|| bad("the time is not a number"));
        let mut out = Daily::default();
        for i in 0..t.len() {
            let d = Day { day: day(&t[i])?, open: f(&o[i]), high: f(&h[i]), low: f(&l[i]), close: f(&c[i]), adj: f(&a[i]), volume: vol[i].as_i64() };
            match out.days.last() {
                Some(p) if p.day > d.day => return Err(bad("the days are out of order")),
                Some(p) if p.day == d.day => { out.days.pop(); }       // during the session today comes as two rows — the later one is the present value
                _ => {}
            }
            out.days.push(d);
        }
        let events = |k: &str, val: &dyn Fn(&Value) -> Option<f64>| -> Res<Vec<(i64, f64)>> {
            let mut e = r["events"][k].as_object().into_iter().flatten().map(|(_, x)| Ok((day(&x["date"])?, val(x).filter(|v| *v > 0.0 && v.is_finite()).ok_or_else(|| bad(&format!("odd {k} {x}")))?))).collect::<Res<Vec<_>>>()?;
            e.sort_by_key(|x| x.0);
            Ok(e)
        };
        let merge = |e: Vec<(i64, f64)>, add: fn(f64, f64) -> f64| e.into_iter().fold(vec![], |mut o: Vec<(i64, f64)>, x| { match o.last_mut() { Some(p) if p.0 == x.0 => p.1 = add(p.1, x.1), _ => o.push(x) } o });
        out.dividends = merge(events("dividends", &|x| x["amount"].as_f64())?, |a, b| a + b);
        out.splits = merge(events("splits", &|x| Some(x["numerator"].as_f64()? / x["denominator"].as_f64()?))?, |a, b| a * b);
        Ok(out)
    }
}
