//! at-data serve --root <quote store> [--registry config/instruments.yaml] [--bind 0.0.0.0:8090] [--snapshot folder] [--state data folder data/ (alert outbox, stock engine progress, data joined daily)] [--files daily-bar folder of the stock engines] [--fx daily exchange-rate file] [--logs folder of the stock heartbeat lines] [--corrected config/corrected_bars.txt]
//!              [--share 0.4] [--price-ms 1000]      share = our part of the exchange's limit
use at_data::{collect::{Cfg, Svc}, door::{curl, Door}, http, httpd};
use std::collections::HashMap;
use std::sync::Arc;

fn main() {
    if let Err(e) = go() { eprintln!("error: {e}"); std::process::exit(1) }
}
fn go() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut o: HashMap<&str, &str> = HashMap::from([("--registry", "config/instruments.yaml"), ("--corrected", "config/corrected_bars.txt"), ("--bind", "0.0.0.0:8090"), ("--share", "0.4"), ("--price-ms", "1000")]);
    const NAMES: [&str; 11] = ["--root", "--registry", "--corrected", "--bind", "--snapshot", "--state", "--files", "--fx", "--logs", "--share", "--price-ms"];
    if a.first().map(String::as_str) != Some("serve") || a.len() % 2 == 0 { return Err("usage: at-data serve --root <folder> …".into()) }
    for x in a[1..].chunks(2) { if !NAMES.contains(&x[0].as_str()) { return Err(format!("unknown option: {}", x[0])) } o.insert(&x[0], &x[1]); }
    let path = |k: &str| o.get(k).map(|x| x.into());
    let num = |k: &str| o[k].parse::<f64>().ok().filter(|x| *x > 0.0).ok_or_else(|| format!("odd value of {k}: {}", o[k]));
    let share = num("--share")?;
    if share > 1.0 { return Err("--share is at most 1".into()) }
    let cfg = Cfg { root: path("--root").ok_or("--root is needed")?, registry: o["--registry"].into(), snapshot: path("--snapshot"), state: path("--state"), files: path("--files"), fx: path("--fx"), logs: path("--logs"), corrected: path("--corrected") };
    let l = std::net::TcpListener::bind(o["--bind"]).map_err(|e| format!("{}: {e}", o["--bind"]))?;
    let s = Svc::open(cfg, Arc::new(Door::new(share, Box::new(curl), at_data::store::wall_ms)))?;
    println!("market data service {} series — {}", s.count(), o["--bind"]);
    s.run_prices(std::time::Duration::from_millis(num("--price-ms")? as u64));
    let t = s.clone();
    std::thread::spawn(move || { t.run(); });
    httpd::serve(l, Default::default(), |_, _| http::BODY_CAP, move |r| http::handle(&s, &r))
}
