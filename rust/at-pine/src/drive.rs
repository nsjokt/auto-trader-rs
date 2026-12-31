//! Runs a converted script once over a file of bars (for comparing and looking into things). Files are read and written only here; generated code does not call this.
//! A file of bars = six little-endian f64 (start ms, open, high, low, close, volume), name = exchange_symbol_interval.bin.
use crate::rt::{norm_tf, resample, run, tf_secs, tf_split, Feed, Script, Sym};
use crate::Bar;
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub fn read(p: &Path) -> Result<Vec<Bar>, String> {
    let b = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
    if b.is_empty() || b.len() % 48 != 0 { return Err(format!("{}: size {} — a bar is not 48 bytes", p.display(), b.len())) }
    let v: Vec<f64> = b.chunks_exact(8).map(|c| f64::from_le_bytes(c.try_into().expect("8 bytes"))).collect();
    let v: Vec<Bar> = v.chunks_exact(6).map(|x| Bar { t: x[0], o: x[1], h: x[2], l: x[3], c: x[4], v: x[5] }).collect();
    if v.windows(2).any(|w| !(w[0].t < w[1].t)) { return Err(format!("{}: the times are not in order", p.display())) }
    Ok(v)
}
/// Folder of bars. Longer minute bars of the chart symbol are made by merging chart bars (as TradingView does) — for the intervals in cut, only that stretch from the file.
pub struct Files { pub dir: PathBuf, pub id: String, pub chart: Vec<Bar>, pub cut: Vec<(String, f64, f64)> }
impl Feed for Files {
    fn bars(&self, sym: &str, tf: &str) -> Result<Vec<Bar>, String> {
        let (n, u) = tf_split(tf);
        let cut = self.cut.iter().find(|c| norm_tf(&c.0) == tf);
        if sym == self.id && u == 'm' && cut.is_none() { return Ok(resample(&self.chart, tf)) }
        let file = |tf: &str| self.dir.join(format!("{}_{tf}.bin", sym.replace(':', "_")));
        let base = format!("1{u}");
        let v = if file(tf).exists() || n == 1.0 || u == 'm' { read(&file(tf))? } else { resample(&read(&file(&base))?, tf) };
        Ok(cut.map_or(v.clone(), |c| v.into_iter().filter(|b| b.t >= c.1 && b.t <= c.2).collect()))
    }
}
/// Arguments: bar-folder exchange:symbol interval start-ms end-ms (up to that bar) tick-size lot-size [--cut interval,start,end]… [--trades file] [--plots file]
pub fn main<A: Script>(make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> Result<A, String>) {
    match go(make, &std::env::args().skip(1).collect::<Vec<_>>()) { Ok(l) => println!("{l}"), Err(e) => { println!("stopped: {e}"); std::process::exit(1) } }
}
fn go<A: Script>(make: impl FnOnce(Sym, &str, Rc<dyn Feed>) -> Result<A, String>, a: &[String]) -> Result<String, String> {
    let [dir, id, tf, from, to, tick, lot, rest @ ..] = a else { return Err("arguments: <folder of bars> <exchange:symbol> <timeframe> <start ms> <end ms> <price tick> <lot step>".into()) };
    let num = |x: &str| x.parse::<f64>().map_err(|_| format!("not a number: {x}"));
    let (from, to, mut cut, mut trades, mut plots) = (num(from)?, num(to)?, vec![], None, None);
    for w in rest.chunks(2) {
        let [k, v] = w else { return Err(format!("no value for {}", w[0])) };
        match k.as_str() { "--cut" => { let p: Vec<&str> = v.split(',').collect(); let [t, a, b] = p[..] else { return Err(format!("--cut {v}")) }; cut.push((t.to_string(), num(a)?, num(b)?)) } "--trades" => trades = Some(v), "--plots" => plots = Some(v), _ => return Err(format!("unknown argument {k}")) }
    }
    let dir = PathBuf::from(dir);
    let chart: Vec<Bar> = read(&dir.join(format!("{}_{tf}.bin", id.replace(':', "_"))))?.into_iter().filter(|b| b.t >= from && b.t <= to).collect();
    if chart.is_empty() { return Err("no bars in that span".into()) }
    let sym = Sym::new(id, num(tick)?, num(lot)?);
    let (n, feed) = (chart.len(), Rc::new(Files { dir, id: id.clone(), chart: chart.clone(), cut }));
    let (s, out) = run(|| make(sym, tf, feed), &chart)?;
    let (w, b) = (s.plots().len(), s.broker());
    let live = (0..w).filter(|j| out.iter().skip(*j).step_by(w).any(|x| x.is_finite() && *x != 0.0)).count();
    if let Some(p) = trades { let t: String = b.closed.iter().map(|t| format!("{},{},{},{},{},{},{},{},{}\n", t.id.replace(',', ";"), t.dir, t.qty, t.entry_t, t.entry, t.exit_t, t.exit, t.exit_id.replace(',', ";"), t.profit)).collect(); std::fs::write(p, format!("id,dir,qty,entry_t,entry,exit_t,exit,exit_id,profit\n{t}")).map_err(|e| format!("{p}: {e}"))? }
    if let Some(p) = plots { let mut t = format!("time,{}\n", s.plots().iter().map(|p| p.replace(',', ";")).collect::<Vec<_>>().join(",")); for (i, x) in chart.iter().enumerate() { t += &format!("{},{}\n", x.t, out[i * w..(i + 1) * w].iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(",")) } std::fs::write(p, t).map_err(|e| format!("{p}: {e}"))? }
    Ok(format!("bars={n} secs={} plots={w} live={live} closed={} open={} net={} fees={} margin_calls={}", tf_secs(tf), b.closed.len(), b.open.len(), b.net, b.closed.iter().map(|t| t.fee).sum::<f64>(), b.margin_calls))
}
