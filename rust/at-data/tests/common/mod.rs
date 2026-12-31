//! A fake exchange and a fake clock. One clock per thread — the tests do the jobs one after another on the spot.
#![allow(dead_code)]
use at_data::{collect::{Cfg, Key, Svc}, door::{Door, Raw}, store::{Row, Series, Store}, venue};
use serde_json::{json, Value};
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::{atomic::{AtomicUsize, Ordering}, Arc, Mutex};

pub const M: i64 = 60_000;
pub const H: i64 = 60 * M;
pub const D: i64 = 24 * H;
/// 2026-12-26 04:00 UTC (Sat)
pub const T0: i64 = 1_798_257_600_000;
thread_local! { static NOW: Cell<i64> = const { Cell::new(T0) } }
pub fn now() -> i64 { NOW.get() }
pub fn at(t: i64) { NOW.set(t) }

pub fn dir(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let d = std::env::temp_dir().join(format!("at_collect_{name}_{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}
pub fn key(id: &str, tf: &str) -> Key { (id.into(), tf.into()) }
pub fn arg<'a>(u: &'a str, k: &str) -> Option<&'a str> { u.split(['?', '&']).find_map(|a| a.strip_prefix(k)?.strip_prefix('=')) }
pub fn int(u: &str, k: &str) -> Option<i64> { arg(u, k)?.parse().ok() }
pub fn ok(v: Value) -> Raw { Raw { status: 200, body: v.to_string().into_bytes(), ..Default::default() } }

/// The close of a bar — different every time but moving only a little.
pub fn px(t: i64) -> f64 { 100.0 + (t / M % 97) as f64 / 10.0 }
/// Binance futures bar answer (as many as asked, running bar included). alter = changes one bar (None = that bar is not there yet).
pub fn klines(u: &str, alter: &dyn Fn(i64, f64) -> Option<f64>) -> Value {
    let step = at_runtime::store::tf_ms(arg(u, "interval").unwrap()).unwrap();
    let (from, n) = (int(u, "startTime").unwrap(), int(u, "limit").unwrap());
    let first = from.div_euclid(step) * step + if from % step > 0 { step } else { 0 };
    (0..n).map(|i| first + i * step).take_while(|t| *t <= now()).filter_map(|t| { let c = alter(t, px(t))?; let c = format!("{c}"); Some(json!([t, c, c, c, c, "10", t + step - 1, "1", 1, "1", "1", "0"])) }).collect()
}
pub fn okx(u: &str, listed: i64) -> Value {
    let step = match arg(u, "bar").unwrap() { "1H" => H, "2H" => 2 * H, "1Dutc" => D, x => panic!("{x}") };
    let (b, a, n) = (int(u, "before").unwrap(), int(u, "after").unwrap(), int(u, "limit").unwrap());
    let mut t: Vec<i64> = (0..).map(|i| (b.div_euclid(step) + 1 + i) * step).take_while(|t| *t < a && *t <= now()).filter(|t| *t >= listed).collect();
    t.reverse();
    json!({"code": "0", "msg": "", "data": t.iter().take(n as usize).map(|t| { let c = format!("{}", px(*t)); json!([t.to_string(), c, c, c, c, "100", "10", "1000", if t + step <= now() { "1" } else { "0" }]) }).collect::<Vec<_>>()})
}
/// An exchange whose clock is right and that has every bar
pub fn good(u: &str) -> Raw {
    if u.contains("/time") { return ok(json!({"serverTime": now(), "data": [{"ts": now().to_string()}]})) }
    if u.contains("/klines") { return ok(klines(u, &|_, c| Some(c))) }
    if u.contains("candles") { return ok(okx(u, 0)) }
    Raw { status: 400, body: br#"{"code":-1121,"msg":"Invalid symbol."}"#.to_vec(), ..Default::default() }
}

pub type Log = Arc<Mutex<Vec<(i64, String)>>>;
pub struct World { pub d: PathBuf, pub s: Arc<Svc>, pub sent: Log }
impl World {
    /// Does everything there is to do now. Returns the addresses that went out meanwhile (clock questions left out).
    pub fn step(&self) -> Vec<String> {
        let n = self.sent.lock().unwrap().len();
        for j in self.s.plan(now()) { self.s.work(j) }
        self.sent.lock().unwrap()[n..].iter().map(|x| x.1.clone()).filter(|u| !u.contains("/time")).collect()
    }
    /// Every 0.2 s until `to`
    pub fn run(&self, to: i64) { while now() < to { at(now() + 200); self.step(); } }
    pub fn bars(&self, k: &Key) -> Vec<Value> { self.s.bars(k, at_data::query::Ask { n: Some(5), ..Default::default() }, "none").unwrap()["bars"].as_array().unwrap().clone() }
    pub fn stat(&self, k: &Key) -> Value { self.s.status().as_array().unwrap().iter().find(|x| x["inst_id"] == k.0.as_str() && x["tf"] == k.1.as_str()).unwrap().clone() }
    /// Number of requests for bars
    pub fn asked(&self) -> usize { self.sent.lock().unwrap().iter().filter(|x| !x.1.contains("/time")).count() }
}
pub fn registry(d: &std::path::Path, series: &[(&str, &str)]) -> PathBuf {
    let p = d.join("instruments.yaml");
    std::fs::write(&p, format!("instruments:\n{}", series.iter().map(|(i, t)| format!("- inst_id: {i}\n  tfs:\n  - {t}\n  tick_size: 1.0e-05\n")).collect::<String>())).unwrap();
    p
}
pub fn row(t: i64, step: i64) -> Row { let c = px(t); Row { open_time: t, open: c, high: c, low: c, close: c, base_vol: 10.0, quote_vol: None, source: "rest".into(), ingested_at: t + step, gate_version: 1, flag: 0 } }
/// Fills the store beforehand with n bars per (symbol, bar length), up to the last one closed before `to`.
pub fn fill(d: &std::path::Path, series: &[(&str, &str)], to: i64, n: i64) {
    let mut w = Store { root: d.into() }.writer().unwrap();
    for (id, tf) in series {
        let (p, base) = venue::parse_id(id).unwrap();
        let (v, m) = p.folder();
        let s = Series::new(v, m, base, tf).unwrap();
        let last = to.div_euclid(s.step) * s.step - s.step;
        w.append(&s, (0..n).map(|i| row(last - (n - 1 - i) * s.step, s.step)).collect(), 0.0, to + H).unwrap();
        w.settle(&s, to).unwrap();
    }
}
pub fn world(name: &str, series: &[(&str, &str)], fill_to: Option<i64>, cfg: impl FnOnce(Cfg) -> Cfg, answer: impl Fn(&str) -> Raw + Send + Sync + 'static) -> World {
    let d = dir(name);
    if let Some(t) = fill_to { fill(&d.join("market"), series, t, 30) }
    open(d.clone(), registry(&d, series), cfg, answer)
}
pub fn open(d: PathBuf, reg: PathBuf, cfg: impl FnOnce(Cfg) -> Cfg, answer: impl Fn(&str) -> Raw + Send + Sync + 'static) -> World {
    let sent: Log = Default::default();
    let log = sent.clone();
    let door = Door::new(0.4, Box::new(move |urls, each| for (i, u) in urls.iter().enumerate() { log.lock().unwrap().push((now(), u.clone())); each(i, answer(u)) }), now);
    let s = Svc::open(cfg(Cfg { root: d.join("market"), registry: reg, ..Default::default() }), Arc::new(door)).unwrap();
    World { d, s, sent }
}
