//! The US stock ledger (M62) — once a day it judges on the last trading day that ended, D, and fills at the open of the next one. Design docs/superpowers/specs/2026-12-10-live-judge-us-design.md, old code scripts/live_judge_us/ (archive branch).
//! Order: check for a duplicate → fill the waiting decision at the open of D (dropped if meant for another day) → settle up to the daily bar of D → (missed if the next open has passed) → collect → judge → keep as the waiting decision.
use super::book::{apply, bar_j, Bar, Event, Exit, Out, Pos, NOTIONAL};
use super::collect::{ask, cut, news, text, Fetch};
use super::js::{self, J};
use super::judge::{judge, pick, sources, Run};
use super::{commit, done, enter, exit_row, failed_why, price, said, status, void, State, JUDGE_MAX};
use crate::{obj, Res};
use at_data::venue::us::{self as cal, DAY_MS};
use at_runtime::replay::{iso_naive, iso_utc};
use std::path::Path;

pub const SYMBOLS: [&str; 14] = ["SPY", "QQQ", "IWM", "TLT", "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "JPM", "XOM", "LLY"];
const ETFS: [&str; 4] = ["SPY", "QQQ", "IWM", "TLT"];
const MACRO: [&str; 3] = ["^VIX", "^TNX", "DX-Y.NYB"];
const FEEDS: [&str; 5] = ["https://www.cnbc.com/id/100003114/device/rss/rss.html", "https://www.cnbc.com/id/20910258/device/rss/rss.html", "https://feeds.content.dowjones.io/public/rss/mw_topstories",
    "https://www.nasdaq.com/feed/rssoutbound?category=Markets", "https://seekingalpha.com/market_currents.xml"];
const SPLIT_TOL: f64 = 0.2;      // an open of the entry bar more than 20 % away from the entry price = a split (the smallest common one, 5:4, is 25 %)
const NO_BAR: &str = "D 일봉 없음";
const INSTR: &str = r#"You are a US equity trader deciding, for each symbol below, what to do from the next regular-session open.
Use ONLY the data in this prompt (daily and weekly bars, VIX, 10-year yield, dollar index, next earnings dates, news headlines).
Do not use tools, files, shell or web search.
For each symbol choose:
- direction: long, short or flat
- mode: trend (stop -5%, trailing 3% after +5%, max 20 sessions) or revert (stop -3%, take profit +3%, max 5 sessions) or flat
- confidence: 1 (coin flip) to 5 (very sure)
- reason: one or two sentences
Reply with JSON only: {"SPY": {...}, "QQQ": {...}, ...} with every symbol.
DATA (bars are [session_ms, open, high, low, close, volume], completed sessions only):
"#;

pub fn prompt(snap: &J) -> Res<String> { Ok(INSTR.to_string() + &pick(snap, &["asof", "session", "market", "macro", "news"])?.with("unavailable_sources", sources(snap)).compact()) }
pub fn judge_us(snap: &J, run: Run) -> Res<J> { Ok(judge(&prompt(snap)?, &SYMBOLS, run)) }

fn template(mode: &str) -> Res<Exit> {
    match mode {
        "trend" => Ok(Exit { stop: 0.05, trail: Some((0.05, 0.03)), tp: None, cap: 20 }),
        "revert" => Ok(Exit { stop: 0.03, trail: None, tp: Some(0.03), cap: 5 }),
        m => Err(format!("unknown mode {m}")),
    }
}
/// Settling on daily bars: time cap (open) → stop and trail (open on a gap) → take-profit (open on a gap). The trail's high uses closes up to the day before — raising it with the same day's high would peek at the order inside the bar.
pub fn settle_daily(p: &Pos, bars: &[Bar], until: i64) -> Res<Result<Pos, Out>> {
    let (t, d, e) = (template(&p.mode)?, p.dir as f64, p.entry_px);
    let (stop, tp, mut peak) = (e * (1.0 - d * t.stop), t.tp.map(|x| e * (1.0 + d * x)), e);
    for (k, (ts, [o, h, l, c, _])) in bars.iter().filter(|b| (p.entry_ms..=until).contains(&b.0)).enumerate() {
        let out = |px: f64, why| Ok(Err(Out { ms: *ts, px, why, gaps: 0 }));
        if k as i64 >= t.cap { return out(*o, "time") }
        let (mut lv, mut why) = (stop, "stop");
        if let Some((_, trail)) = t.trail.filter(|x| d * (peak - e) / e >= x.0) { let tr = peak * (1.0 - d * trail); if d * (tr - lv) > 0.0 { (lv, why) = (tr, "trail") } }
        if d * (o - lv) <= 0.0 { return out(*o, why) }
        if if d > 0.0 { *l <= lv } else { *h >= lv } { return out(lv, why) }
        if let Some(tp) = tp {
            if d * (o - tp) >= 0.0 { return out(*o, "tp") }
            if if d > 0.0 { *h >= tp } else { *l <= tp } { return out(tp, "tp") }
        }
        peak = if d > 0.0 { peak.max(*c) } else { peak.min(*c) };
    }
    Ok(Ok(Pos { peak_px: peak, ..p.clone() }))
}
/// Cost of one side for US stocks: half spread 1.5 bp, and on a sale an estimate of SEC fee and TAF.
fn side_cost(sell: bool) -> f64 { let c = 1.5 / 10_000.0 + 0.0; if sell { c + (0.0000278 + 0.1 / 10_000.0) } else { c } }
pub fn exit(p: &Pos, x: &Out, cycle: &str) -> J {
    let (gross, cost) = (p.gross(x.px), NOTIONAL * (side_cost(p.dir < 0) + side_cost(p.dir > 0)));
    exit_row(p, x, cycle, "hold_d", (x.ms - p.entry_ms) as f64 / DAY_MS as f64).merge(obj! {"ret_gross" => gross / NOTIONAL, "cost_usd" => cost, "funding_usd" => 0.0, "funding_missing" => false, "pnl_usd" => gross - cost, "flip_pnl_usd" => -gross - cost})
}

/// Day = days since 1970-01-01. A bar's time = UTC midnight of the date of that trading day (ms).
pub struct World<'a> { pub clock: &'a dyn Fn() -> i64, pub collect: &'a dyn Fn(i64) -> Res<J>, pub judge: &'a dyn Fn(&J) -> Res<J>, pub bars: &'a dyn Fn(&str, i64, i64) -> Vec<Bar> }

pub fn run_session(now: i64, root: &Path, w: &World) -> Res<J> {
    let Some(_lock) = enter(root)? else { return Ok(obj! {"status" => "locked"}) };
    let day = cal::last_done(now.div_euclid(1000));
    let (cycle, d_ms) = (cal::iso(day), day * DAY_MS);
    if done(root, &cycle)? { return Ok(said("duplicate", &cycle)) }
    let mut st = State::load(root)?;
    let head = |s: &str| obj! {"cycle" => cycle.as_str(), "at" => iso_utc(now), "status" => s};
    let pend = st.rest.some("pending").cloned();
    st.rest.set("pending", J::Null);
    let (target, wanted) = match &pend { Some(p) => (p.str("for")?.to_string(), p.get("decisions").cloned().ok_or("shape of the waiting decision")?), None => (String::new(), obj! {}) };
    if target > cycle {      // the run before saved the state and died before the judgement line — write that judgement without calling the model again
        let mut t = super::book::Txn::default();
        t.add(root, "judgments.jsonl", head("recovered").merge(obj! {"for" => target, "decisions" => wanted, "failures" => obj! {}}))?;
        t.commit(root)?;
        return Ok(said("recovered", &cycle));
    }
    let mut recs = vec![];
    let start = st.book.iter().map(|x| x.1.entry_ms.div_euclid(DAY_MS)).min().unwrap_or(day).min(day) - 7;
    let mut need: Vec<&str> = st.book.iter().map(|x| x.0.as_str()).chain(wanted.obj().iter().map(|x| x.0.as_str())).collect();
    need.sort_unstable();
    need.dedup();
    let mut bars: Vec<(String, Vec<Bar>)> = need.into_iter().map(|s| (s.into(), (w.bars)(s, start, day))).collect();
    for (s, p) in &st.book {      // a history fetched again has changed backwards after a split → turned back into the unit of the entry price
        let rows = &mut bars.iter_mut().find(|x| x.0 == *s).unwrap().1;
        let Some(open) = rows.iter().find(|r| r.0 == p.entry_ms).map(|r| r.1[0]).filter(|o| *o > 0.0) else { continue };
        let f = p.entry_px / open;
        if (f - 1.0).abs() <= SPLIT_TOL { continue }
        for r in rows.iter_mut() { for x in &mut r.1[..4] { *x *= f } }
        recs.push(obj! {"type" => "split_adjust", "cycle" => cycle.as_str(), "coin" => s.as_str(), "factor" => f});
    }
    let today = |i: usize| bars.iter().filter_map(|(s, b)| b.last().filter(|b| b.0 == d_ms && b.1[i] > 0.0).map(|b| (s.clone(), b.1[i]))).collect::<Vec<_>>();
    let (opens, mark) = (today(0), today(3));
    let failed: Vec<String> = st.book.iter().map(|x| x.0.clone()).filter(|s| price(&mark, s).is_none()).collect();
    let miss = |kind: &str, s: &str| obj! {"type" => kind, "cycle" => cycle.as_str(), "coin" => s, "error" => NO_BAR};
    if target == cycle {
        let dec = J::Obj(wanted.obj().iter().map(|(s, d)| (s.clone(), if price(&opens, s).is_some() { d.clone() } else { J::Null })).collect());
        recs.extend(wanted.obj().iter().filter(|(s, d)| *d != J::Null && price(&opens, s).is_none()).map(|(s, _)| miss("entry_failed", s)));
        for e in apply(&mut st.book, &dec, &|s| price(&opens, s), d_ms)? { recs.push(match e { Event::Close(p, x) => exit(&p, &x, &cycle), Event::Note(n) => n.with("cycle", cycle.as_str()) }) }
    } else if pend.is_some() { recs.push(obj! {"type" => "pending_expired", "cycle" => cycle.as_str(), "for" => target}) }
    for (s, p) in st.book.clone() {
        if failed.contains(&s) { recs.push(miss("settle_failed", &s)); continue }
        let at = st.book.iter().position(|x| x.0 == s).unwrap();
        match settle_daily(&p, &bars.iter().find(|x| x.0 == s).unwrap().1, d_ms)? { Ok(q) => st.book[at].1 = q, Err(x) => { recs.push(exit(&p, &x, &cycle)); st.book.remove(at); } }
    }
    let next = (day + 1..).find(|d| cal::is_trading_day(*d)).unwrap();
    let opens_at = cal::session(next).unwrap().0 * 1000;
    if now >= opens_at { commit(root, &mut st, &cycle, recs, &mark, head("missed"), None)?; return Ok(said("missed", &cycle)) }
    let snap = (w.collect)(day)?;
    let t0 = (w.clock)();
    let mut j = match snap.some("bars_missing") { Some(l) => skipped(l), None => (w.judge)(&snap)? };
    let judged = (w.clock)();
    if judged - t0 > JUDGE_MAX { j = void(j, "timeout") } else if judged >= opens_at { j = void(j, "late") }      // a judgement made after the open it would fill at could be seen is not used
    let (mut dec, mut fails) = (j.get("decisions").cloned().ok_or("shape of the decisions")?, j.some("failures").cloned().unwrap_or(obj! {}));
    for s in failed.iter().filter(|s| dec.get(s).is_some()).cloned().collect::<Vec<_>>() { dec.set(&s, J::Null); fails.set(&s, "settle_failed") }
    let to = cal::iso(next);
    st.rest.set("pending", obj! {"for" => to.as_str(), "decisions" => dec.clone()});
    let s = status(&dec);
    let why = failed_why(s, &j, &[], &[]);
    commit(root, &mut st, &cycle, recs, &mark, head(s).with("for", to).merge(j).with("decisions", dec).with("failures", fails), Some(snap))?;
    Ok(match why { Some(e) => said(s, &cycle).with("error", e), None => said(s, &cycle) })
}
/// A cycle without daily bars = the model is not called. So that no decision made on empty bars gets into the ledger (12-27 user decision 29).
fn skipped(lost: &J) -> J {
    let all = |x: J| J::Obj(SYMBOLS.iter().map(|s| (s.to_string(), x.clone())).collect());
    obj! {"decisions" => all(J::Null), "failures" => all("자료 없음".into()), "error" => format!("자료 없음: {}", lost.dumps())}
}

/// Yahoo daily bars [a, b] (days) — adjusted for splits only. If they do not come, an empty list (as in the old ledger: the reason goes to stderr only, the model sees empty bars).
pub fn daily_bars(get: Fetch, sym: &str, a: i64, b: i64) -> Vec<Bar> { chart(get, sym, a, b).unwrap_or_else(|e| { eprintln!("{sym} daily bars: {e}"); vec![] }) }
fn chart(get: Fetch, sym: &str, a: i64, b: i64) -> Res<Vec<Bar>> {
    let v = ask(get, &format!("https://query2.finance.yahoo.com/v8/finance/chart/{}?period1={}&period2={}&interval=1d&includePrePost=false", sym.replace('^', "%5E"), (a - 1) * 86_400, (b + 2) * 86_400))?;
    let r = v.get("chart").and_then(|c| c.get("result")).and_then(|r| r.arr().first()).ok_or("답 모양")?;
    let zone = r.get("meta").and_then(|m| m.int("gmtoffset").ok()).ok_or("시간대 없음")?;
    let q = r.get("indicators").and_then(|q| q.get("quote")).and_then(|q| q.arr().first()).ok_or("가격 없음")?;
    let cols = ["open", "high", "low", "close", "volume"].map(|k| q.get(k).map(J::arr).unwrap_or_default());
    let mut out: Vec<Bar> = vec![];
    for (i, t) in r.get("timestamp").map(J::arr).unwrap_or_default().iter().enumerate() {
        let day = (t.i().ok_or("시각 모양")? + zone).div_euclid(86_400);
        let x = cols.map(|c| c.get(i).and_then(J::n).unwrap_or(f64::NAN));
        if !(a..=b).contains(&day) || x[3].is_nan() { continue }
        if out.last().is_some_and(|p| p.0 == day * DAY_MS) { out.pop(); }      // a day that has just ended comes as two rows — the later one is the present value
        out.push((day * DAY_MS, x));
    }
    Ok(out)
}
/// The next earnings date. It comes with Yahoo's page of the symbol — the same data as calendarEvents that the old ledger got through yfinance (that address refuses anything but a browser).
pub fn earnings(get: Fetch, sym: &str) -> Res<Option<String>> {
    let page = text(get(&format!("https://finance.yahoo.com/quote/{sym}/"))?)?;
    for part in page.split("<script type=\"application/json\"").skip(1) {
        let Some((tag, rest)) = part.split_once('>') else { continue };
        if !tag.contains(&format!("quoteSummary/{sym}?")) { continue }
        let body = js::parse(rest.split("</script>").next().unwrap_or(""))?.str("body").and_then(js::parse)?;
        let Some(e) = body.get("quoteSummary").and_then(|q| q.get("result")).and_then(|r| r.arr().first()).and_then(|r| r.get("calendarEvents")).and_then(|c| c.get("earnings")) else { continue };
        return e.get("earningsDate").map(J::arr).unwrap_or_default().first().map(|d| d.int("raw").map(|t| cal::iso(t.div_euclid(86_400)))).transpose();
    }
    Err("종목 화면에 실적일 자료가 없음".into())
}
fn weekly(rows: &[Bar]) -> Vec<Bar> {
    let mut o: Vec<Bar> = vec![];
    for (t, x) in rows {
        let k = (t.div_euclid(DAY_MS) - (t.div_euclid(DAY_MS) + 3).rem_euclid(7)) * DAY_MS;      // Monday
        match o.last_mut().filter(|w| w.0 == k) { Some((_, w)) => *w = [w[0], w[1].max(x[1]), w[2].min(x[2]), x[3], w[4] + x[4]], None => o.push((k, *x)) }
    }
    o
}
/// Closing time of that trading day in New York time (2026-12-24T13:00:00-05:00) — these characters go into the prompt.
pub fn closing(day: i64) -> Res<String> {
    let (open, close) = cal::session(day).ok_or("거래일이 아님")?;
    let behind = open - day * DAY_MS - 34_200_000;      // the open is always 09:30 New York
    Ok(format!("{}-{:02}:00", iso_naive((close - behind) * 1000), behind / 3_600_000))
}
pub fn collect(day: i64, get: Fetch) -> Res<J> {
    let asof = cal::session(day).ok_or("거래일이 아님")?.1 * 1000;
    let last = |b: &[Bar], n: usize| b[b.len().saturating_sub(n)..].to_vec();
    let (mut errors, mut market, mut mac) = (obj! {}, obj! {}, obj! {});
    let mut lost = obj! {};
    // Asks up to three times — so that one failure does not cost a day's judgement. If something is still missing its name is kept and that cycle is not judged (skipped)
    let mut daily = |s: &str| {
        let mut b = vec![];
        for i in 0..3 {
            if i > 0 { super::nap(2.0) }
            match chart(get, s, day - 120, day).and_then(|x| { let r = whole(&x, MACRO.contains(&s), day); b = x; r }) { Ok(()) => return b, Err(e) if i == 2 => { eprintln!("{s} daily bars: {e}"); lost.set(s, cut(&e, 200)) } Err(_) => {} }      // asked again — of the reasons the last one stays
        }
        b
    };
    let rows: Vec<Vec<Bar>> = SYMBOLS.iter().map(|s| daily(s)).collect();
    for (s, b) in SYMBOLS.iter().zip(rows) {
        let next = if ETFS.contains(s) { None } else { earnings(get, s).unwrap_or_else(|e| { errors.set(&format!("{s}:earnings"), cut(&e, 200)); None }) };
        market.set(s, obj! {"bars_1d" => last(&b, 30).iter().map(bar_j).collect::<Vec<_>>(), "bars_1w" => last(&weekly(&b), 12).iter().map(bar_j).collect::<Vec<_>>(), "next_earnings" => next});
    }
    for m in MACRO { mac.set(m, last(&daily(m), 30).iter().map(|b| b.1[3]).collect::<Vec<f64>>()) }
    let feeds: Vec<String> = FEEDS.map(String::from).into_iter().chain(SYMBOLS.iter().filter(|s| !ETFS.contains(s)).map(|s| format!("https://feeds.finance.yahoo.com/rss/2.0/headline?s={s}&region=US&lang=en-US"))).collect();
    let (news, nerr) = news(asof, get, &feeds, 60);
    Ok(obj! {"asof" => closing(day)?, "session" => cal::iso(day), "market" => market, "macro" => mac, "news" => news, "errors" => errors.merge(nerr)}.merge(if lost.obj().is_empty() { lost } else { obj! {"bars_missing" => lost} }))
}
/// Are the 30 bars the model will see all there? For macro indices the last day is not looked at, because bond holidays differ from stock holidays.
fn whole(b: &[Bar], index: bool, day: i64) -> Res<()> {
    if b.len() < 30 { return Err(format!("봉 {}개뿐", b.len())) }
    if !index && b.last().is_none_or(|x| x.0 != day * DAY_MS) { return Err(format!("{} 봉이 없음", cal::iso(day))) }
    if b[b.len() - 30..].iter().any(|x| x.1[..4].iter().any(|v| !(*v > 0.0 && v.is_finite()))) { return Err("이상한 값".into()) }
    Ok(())
}
