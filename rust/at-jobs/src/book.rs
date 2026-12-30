//! OKX 무기한 호가 요약 → data/orderbook/ob_YYYYMMDD.parquet: 매분 10종목, 종목마다 한 줄. scripts/orderbook_collector.py 에서 옮김. 지나간 호가는 다시 못 받는다.
//! 열: ts(ms)·symbol·mid·spread_bp · bid_b·ask_b = 중간가 ±b% 안에 걸린 금액(USD, 호가가 거기까지 안 닿으면 빈칸) · b0p·b0q·a0p·a0q … = 가까운 10호가의 가격·코인 수량.
use crate::daily::{append, mark, Cell, Row};
use crate::liq::instruments;
use crate::web::{many, num, Many};
use crate::{replace, Res};
use at_runtime::live::{catch_signals, STOP};
use at_runtime::{ledger::now_s, replay::iso_utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

const COINS: [&str; 10] = ["BTC", "ETH", "SOL", "XRP", "DOGE", "BNB", "ADA", "LINK", "AVAX", "SUI"];
const BANDS: [(f64, &str); 4] = [(0.1, "0.1"), (0.5, "0.5"), (1.0, "1.0"), (2.0, "2.0")];      // %
const TOP: usize = 10;
const KEEP: usize = 14_400;      // 디스크에 못 적는 동안 들고 있을 줄(하루치)

pub fn cols() -> Vec<(String, char)> {
    let mut c = vec![("ts".into(), 'i'), ("symbol".into(), 's'), ("mid".into(), 'f'), ("spread_bp".into(), 'f')];
    for (_, b) in BANDS { for s in ["bid", "ask"] { c.push((format!("{s}_{b}"), 'f')) } }
    for i in 0..TOP { for s in ["b", "a"] { for x in ["p", "q"] { c.push((format!("{s}{i}{x}"), 'f')) } } }
    c
}
pub fn key(r: &Row) -> String { format!("{:?}", &r[..2]) }

/// 호가판 하나 → 한 줄. 수량 = 계약 수 × ct(코인). 값이 말이 안 되면(0원·음수·살 값이 팔 값보다 비쌈) None.
pub fn summarize(book: &Value, ct: f64, symbol: &str) -> Option<Row> {
    let side = |k: &str| book[k].as_array()?.iter().map(|x| Some((num(&x[0])?, num(&x[1])? * ct))).collect::<Option<Vec<(f64, f64)>>>().filter(|v| !v.is_empty());
    let (bids, asks, ts) = (side("bids")?, side("asks")?, num(&book["ts"])?);
    if ct <= 0.0 || ts <= 0.0 || bids.iter().chain(&asks).any(|x| x.0 <= 0.0 || x.1 < 0.0) || bids[0].0 >= asks[0].0 { return None }
    let mid = (bids[0].0 + asks[0].0) / 2.0;
    let mut r = vec![Cell::I(ts as i64), Cell::S(symbol.into()), Cell::F(mid), Cell::F((asks[0].0 - bids[0].0) / mid * 1e4)];
    for (b, _) in BANDS {
        let (lo, hi) = (mid * (1.0 - b / 100.0), mid * (1.0 + b / 100.0));
        let sum = |l: &[(f64, f64)], near: &dyn Fn(f64) -> bool| Cell::F(l.iter().filter(|x| near(x.0)).map(|x| x.0 * x.1).sum::<f64>() + 0.0);
        r.push(if bids[bids.len() - 1].0 <= lo { sum(&bids, &|p| p >= lo) } else { Cell::No });
        r.push(if asks[asks.len() - 1].0 >= hi { sum(&asks, &|p| p <= hi) } else { Cell::No });
    }
    for i in 0..TOP { for l in [&bids, &asks] { r.extend(l.get(i).map_or([Cell::No, Cell::No], |x| [Cell::F(x.0), Cell::F(x.1)])) } }
    Some(r)
}

/// 10종목 한 번. 한 종목이 실패해도 나머지는 남는다. (줄, 실패한 까닭들)
pub fn snapshot(ct: &HashMap<String, f64>, get: Many) -> (Vec<Row>, Vec<String>) {
    let (mut rows, mut bad) = (vec![], vec![]);
    let got = get(&COINS.map(|c| format!("https://www.okx.com/api/v5/market/books-full?instId={c}-USDT-SWAP&sz=5000")));
    for (i, c) in COINS.iter().enumerate() {
        let (code, body) = got.get(i).map_or((0, ""), |g| (g.0, &g.1[..]));
        let v = serde_json::from_str::<Value>(body).ok().filter(|v| code == 200 && v["code"] == "0");
        match v.and_then(|v| summarize(&v["data"][0], ct.get(&format!("{c}-USDT-SWAP")).copied().unwrap_or(0.0), &format!("{c}USDT"))) {
            Some(r) => rows.push(r),
            None => bad.push(format!("{c}: HTTP {code} {}", body.chars().take(120).collect::<String>())),
        }
    }
    (rows, bad)
}

#[derive(Default)]
pub struct Book { ct: HashMap<String, f64>, ct_at: f64, held: Vec<Row>, pub missed: u64 }
impl Book {
    /// 한 분의 일. 못 적은 줄은 들고 있다가 다음 분에 함께 적는다.
    pub fn minute(&mut self, dir: &Path, now: f64, get: Many) -> Res<usize> {
        if self.ct.is_empty() || now - self.ct_at > 86_400.0 { match instruments(get) { Ok(m) => (self.ct, self.ct_at) = (m, now), Err(e) => eprintln!("{e}") } }
        let (rows, bad) = snapshot(&self.ct, get);
        let n = rows.len();
        for b in &bad { eprintln!("{} not received {b}", &iso_utc((now * 1e6) as i64)[..19]) }
        self.missed += bad.len() as u64;
        self.held.extend(rows);
        self.held.drain(..self.held.len().saturating_sub(KEEP));
        append(dir, "ob", &cols(), self.held.clone(), &key)?;
        self.held.clear();
        if n == 0 { return Err(format!("{} symbols: not one book, all not received — {}", COINS.len(), bad.join(" / ").chars().take(300).collect::<String>())) }      // the time in the state file is not moved — the screen reads from it whether this is alive
        let min = (now / 60.0) as i64;
        mark(dir, min, min)?;
        replace(&dir.join("collector_status.json"), &json!({"rows": n, "coins": COINS.len(), "updated": iso_utc((now * 1e6) as i64), "missed": self.missed}).to_string())?;
        Ok(n)
    }
}

pub fn run(dir: &Path) -> Res<()> {
    catch_signals();
    eprintln!("order book recording starts");
    let (mut b, mut next) = (Book::default(), now_s());
    while !STOP.load(Ordering::SeqCst) {
        if now_s() < next { std::thread::sleep(Duration::from_millis(200)); continue }
        if let Err(e) = b.minute(dir, now_s(), &|u| many(u, 4, 10)) { eprintln!("this minute failed (again next minute): {e}") }
        next = ((now_s() / 60.0).floor() + 1.0) * 60.0;      // 매분 정각 — 늦어진 만큼 밀리지 않는다
    }
    Ok(())
}
