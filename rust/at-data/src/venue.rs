//! Where to ask what differs by market: symbol names, the address to ask, reading the answer, trading days. No network here (door.rs sends).
//! One file per market family in venue/, and one list of them (`markets!` below). No method has a default body: a market that leaves one out does not compile, and "it does not have that" is written there as None or Err.
//! The rest of the code never names a market — it asks the list (tests/markets.rs refuses a name anywhere else).
use crate::{calendar::Calendar, source::{Second, Source}, store::Row};
use at_runtime::{data::Res, store::tf_ms};
use serde_json::Value;
use std::collections::HashMap;

mod binance;
mod kr;
mod okx;
mod upbit;
pub mod us;

macro_rules! markets { ($($name:ident = $market:path,)+) => {
    /// The key of a market (map keys, jobs). Its order is the order of the list, and status, alerts and requests come out in it.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum Place { $($name),+ }
    impl Place {
        pub const ALL: &'static [Place] = &[$(Place::$name),+];
        fn market(self) -> &'static dyn Market { match self { $(Place::$name => &$market),+ } }
    }
} }
markets! {
    BnPerp = binance::PERP,
    BnSpot = binance::SPOT,
    OkxPerp = okx::PERP,
    OkxSpot = okx::SPOT,
    Upbit = upbit::KRW,
    Us = us::US,
    Kr = kr::KR,
}

impl Place {
    pub fn kind(self) -> Kind { self.market().kind() }
    pub fn exchange(self) -> Option<&'static dyn Exchange> { match self.kind() { Kind::Exchange(x) => Some(x), Kind::Stocks(_) => None } }
    pub fn stocks(self) -> Option<&'static dyn Stocks> { match self.kind() { Kind::Exchange(_) => None, Kind::Stocks(s) => Some(s) } }
}
/// A key answers what every market answers: `place.door()`.
impl std::ops::Deref for Place { type Target = dyn Market; fn deref(&self) -> &Self::Target { self.market() } }

/// The two families are asked in different ways: an exchange a page of bars at a time, a stock market one file per symbol.
#[derive(Clone, Copy)]
pub enum Kind { Exchange(&'static dyn Exchange), Stocks(&'static dyn Stocks) }

/// How an inst_id is spelt: `<venue>:<before><base><after>.<market>`.
pub struct Id { pub venue: &'static str, pub market: &'static str, pub before: &'static str, pub after: &'static str }
impl Id { pub fn name(&self, base: &str) -> String { format!("{}{base}{}", self.before, self.after) } }

pub trait Market: Sync {
    fn kind(&'static self) -> Kind;
    fn id(&self) -> Id;
    /// Characters a base may have besides A-Z and 0-9.
    fn more_chars(&self) -> &'static str;
    /// Folder names in the store (exchange, market)
    fn folder(&self) -> (&'static str, &'static str);
    /// The name the request door uses (what rests).
    fn door(&self) -> &'static str;
    /// The symbol its source knows.
    fn symbol(&self, base: &str) -> String;
    /// The name written into the automatic registry ("venue_symbol").
    fn registry_name(&self, base: &str) -> String;
    fn calendar_id(&self) -> &'static str;
    /// Its own word for a bar length. None = it does not serve that length.
    fn bar_name(&self, tf: &str) -> Option<&'static str>;
    /// false = its bars are only passed through to charts, never stored.
    fn collects(&self) -> bool;
}

/// An address and how to read its answer. None = the exchange has no such address.
pub type Feed<T> = Option<(String, fn(&Value) -> T)>;
/// Symbol name at the exchange → (price, exchange time — 0 if not given)
pub type Prices = HashMap<String, (f64, i64)>;
/// (ms, price, coins, did the buyer take)
pub type Trade = (i64, f64, f64, bool);
/// Its reader also takes the lot = how many coins one unit of quantity is.
pub type TradeFeed = Option<(String, fn(&Value, f64) -> Option<Vec<Trade>>)>;
/// Which bars to ask for: n bars of `step` from `since` (inclusive). `left` = how many bars there are from `since` to now.
pub struct Span { pub since: i64, pub step: i64, pub left: i64, pub n: i64 }

/// Open 24 hours a day.
pub trait Exchange: Market {
    /// Its name in /pass and in the chart addresses.
    fn chart_name(&self) -> &'static str;
    /// How many bars one request brings
    fn page(&self) -> i64;
    fn bars_url(&self, base: &str, tf: &str, s: Span) -> Res<String>;
    /// For charts: n bars before `before` (excluded), without it the latest. bar = bar_name(tf).
    fn chart_url(&self, base: &str, bar: &str, before: Option<i64>, n: i64) -> String;
    /// Bar answer → by time. With an unexpected shape nothing of it is used. open_too = the running bar as well (for charts).
    fn read_bars(&self, v: &Value, open_too: bool, now_ms: i64) -> Res<Vec<Row>>;
    /// true = an empty answer only means that the asked window is empty (before the listing), not that there are no more bars.
    fn answers_window_only(&self) -> bool;
    /// The market whose clock this one shares.
    fn clock_of(&self) -> Place;
    fn clock(&self) -> Feed<Option<i64>>;
    /// All prices at once. None = no live price (nor book, nor trades) is given for its symbols.
    fn prices(&self) -> Feed<Prices>;
    /// true = prices are polled only while someone keeps asking for them.
    fn prices_on_request(&self) -> bool;
    /// Change over a day (the watch list beside the chart): price and %.
    fn day(&self, base: &str) -> Feed<Option<(f64, f64)>>;
    /// The last n trades, oldest first.
    fn trades(&self, base: &str, n: i64) -> TradeFeed;
    /// Symbols traded now and their contract size (in coins).
    fn listing(&self, base: &str) -> Feed<Res<HashMap<String, f64>>>;
}

/// Sessions of one country, one file of daily bars per symbol (equity.rs).
pub trait Stocks: Market {
    fn calendar(&self) -> &'static dyn Calendar;
    /// The country as messages name it.
    fn country(&self) -> &'static str;
    /// What its prices are in.
    fn currency(&self) -> &'static str;
    /// The time zone the source must report for a symbol of this market.
    fn zone(&self) -> &'static str;
    /// How long after a bar is final its absence is still normal.
    fn late_ms(&self) -> i64;
    /// Who gives its daily bars (source.rs).
    fn source(&self) -> &'static dyn Source;
    /// Who else knows the close of a session, to compare it with. None = nobody is asked.
    fn second_source(&self) -> Option<Second>;
    /// Tax taken from every sale (share of the amount), the highest there was since the first stored bar.
    fn sale_tax(&self) -> f64;
}
/// Tax on a sale there. Coins = none.
pub fn sale_tax(venue: &str, market: &str) -> f64 { Place::ALL.iter().find(|p| p.folder() == (venue, market)).and_then(|p| p.stocks()).map_or(0.0, |s| s.sale_tax()) }

/// "BINANCE:BTCUSDT.PERP" → (Binance perpetual, "BTC"). An unknown form = None.
pub fn parse_id(id: &str) -> Option<(Place, &str)> {
    let (v, rest) = id.split_once(':')?;
    let (sym, m) = rest.rsplit_once('.')?;
    let p = *Place::ALL.iter().find(|p| { let i = p.id(); (i.venue, i.market) == (v, m) })?;
    let i = p.id();
    let base = sym.strip_prefix(i.before)?.strip_suffix(i.after)?;
    let ok = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || p.more_chars().contains(c);
    ((1..=20).contains(&base.len()) && base.chars().all(ok)).then_some((p, base))
}
pub fn by_chart_name(name: &str) -> Option<Place> { Place::ALL.iter().copied().find(|p| p.exchange().is_some_and(|x| x.chart_name() == name)) }
pub fn chart_names() -> String { let mut l: Vec<&str> = Place::ALL.iter().filter_map(|p| Some(p.exchange()?.chart_name())).collect(); l.sort(); l.join("·") }

/// Does the exchange give this interval?
pub fn has_tf(p: Place, tf: &str) -> bool { p.bar_name(tf).is_some() }
pub(crate) fn no_tf(door: &str, tf: &str) -> String { format!("{door} does not give the interval {tf}") }
fn no_bars(base: &str) -> String { format!("{base}: an exchange whose bars are not collected") }

/// n bars forward from since (included). Asks only for what the exchange would give — asking for more than needed uses several times the limit (12-23).
pub fn bars_url(p: Place, base: &str, tf: &str, since: i64, now_ms: i64) -> Res<String> {
    let step = tf_ms(tf)?;
    let x = p.exchange().ok_or_else(|| no_bars(base))?;
    let left = (now_ms - since).div_euclid(step) + 2;
    let n = left.clamp(1, x.page());
    x.bars_url(base, tf, Span { since, step, left, n })
}
pub fn chart_url(p: Place, base: &str, tf: &str, before: Option<i64>, n: i64) -> Res<String> {
    let (x, bar) = p.exchange().zip(p.bar_name(tf)).ok_or_else(|| no_tf(p.door(), tf))?;
    Ok(x.chart_url(base, bar, before, n.clamp(1, x.page())))
}

// ---- readers shared by exchanges

/// Exchanges also give numbers as text.
fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite()) }
fn ms(v: &Value) -> Option<i64> { v.as_i64().or_else(|| v.as_str()?.parse().ok()) }
fn short(v: &Value) -> String { v.to_string().chars().take(160).collect() }

fn row(t: i64, x: [&Value; 5], now_ms: i64) -> Option<Row> {
    let [open, high, low, close, base_vol] = x.map(num);
    Some(Row { open_time: t, open: open?, high: high?, low: low?, close: close?, base_vol: base_vol?, quote_vol: None, source: "rest".into(), ingested_at: now_ms, gate_version: 0, flag: 0 })
}
/// v = the whole answer, list = its bars. one: None = odd shape (the whole answer is an error), Some(None) = a bar to leave out.
fn rows(v: &Value, list: &Value, one: impl Fn(&Value) -> Option<Option<Row>>) -> Res<Vec<Row>> {
    let bad = |x: &Value| format!("odd bar shape {}", short(x));
    let mut out = vec![];
    for x in list.as_array().ok_or_else(|| bad(v))? { out.extend(one(x).ok_or_else(|| bad(x))?) }
    out.sort_by_key(|r| r.open_time);
    Ok(out)
}
pub fn read_clock(v: &Value) -> Option<i64> { ms(&v["serverTime"]).or_else(|| ms(&v["data"][0]["ts"])).filter(|t| *t > 0) }
/// Symbols priced at 0 (delisted) are left out. No list = empty — the caller (poll_prices) counts it as an error.
fn prices(list: &Value, [sym, px, at]: [&str; 3]) -> Prices {
    list.as_array().into_iter().flatten().filter_map(|x| Some((x[sym].as_str()?.to_string(), (num(&x[px]).filter(|p| *p > 0.0)?, ms(&x[at]).unwrap_or(0))))).collect()
}
fn moved(px: &Value, was: &Value) -> Option<(f64, f64)> { Some((num(px)?, (num(px)? / num(was).filter(|x| *x > 0.0)? - 1.0) * 100.0)) }
/// No list or an empty answer is an error — never read as "everything was delisted" (for an unknown symbol the exchange answers with an error code).
fn listed<'a>(v: &'a Value, key: &str) -> Res<&'a Vec<Value>> { v[key].as_array().filter(|a| !a.is_empty()).ok_or_else(|| format!("the symbol list is empty {}", short(v))) }
