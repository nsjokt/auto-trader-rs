//! The settlement screen (reports/settlement.html) — summary and history tables as text. Frame = page.html.
use super::name;
use crate::text::{comma, html, num};
use serde_json::Value;
use std::collections::BTreeSet;

fn usd(v: &Value) -> String { v.as_f64().map_or("–".into(), |v| format!("{}${}", if v < 0.0 { "−" } else { "" }, comma(v, 0))) }
fn sign(v: f64) -> &'static str { if v > 0.0 { "+" } else if v < 0.0 { "−" } else { "" } }
/// A cell with a sign — coloured only by the sign. unit = "$" or "%". tip = the text shown under the mouse.
fn signed(v: &Value, unit: &str, tip: &str) -> String {
    let Some(v) = v.as_f64() else { return "<td>–</td>".into() };
    let class = if v > 0.0 { "pos" } else if v < 0.0 { "neg" } else { "" };
    let (d, n, p) = if unit == "$" { ("$", 0, "") } else { ("", 1, "%") };
    format!("<td{tip} class=\"{class}\">{}{d}{}{p}</td>", sign(v), comma(v, n))
}
fn pn(v: &Value, unit: &str) -> String { signed(v, unit, "") }
fn f(v: &Value) -> f64 { v.as_f64().unwrap_or(f64::NAN) }      // a missing one shows as NaN, not 0
/// A number as it is written, None when missing (the notation of the Python days — the same as the old dates on the screen).
fn raw(v: &Value) -> String { v.as_f64().map_or("None".into(), num) }
fn text<'a>(v: &'a Value) -> &'a str { v.as_str().unwrap_or("") }
fn or_dash(v: &Value) -> String { v.as_f64().filter(|x| *x != 0.0).map_or("–".into(), num) }

/// The two cells 'just holding' and 'deposit', per year.
fn versus(r: &Value) -> String {
    let (h, c) = (&r["bench"]["hold"], &r["bench"]["cash"]);
    let tip = format!(" title=\"{} total {:+.1}% · max drawdown {:.1}%\"", html(text(&h["name"])), f(&h["total_pct"]), f(&h["mdd_pct"]));
    (if h.is_object() { signed(&h["cagr_pct"], "%", &tip) } else { "<td>–</td>".into() }) + &pn(&c["cagr_pct"], "%")
}
fn record(s: &Value, k: &str) -> String {
    let r = &s["records"][k];
    if r.is_object() { format!("<a href=\"{}\">trades CSV</a> · <a href=\"{}\">chart</a>", html(text(&r["csv"])), html(text(&r["png"]))) } else { "–".into() }
}

/// hist = the grand-total rows of the history (newest date first): date · commit · config · final · net profit · per year · drawdown · Sharpe.
pub fn page(s: &Value, wallets: &[String], records: &[String], hist: &[Vec<String>]) -> String {
    let (t, c) = (&s["total"], &s["crypto"]);
    let list = |k: &str| s[k].as_array().into_iter().flatten();
    let pts: Vec<(&str, f64)> = list("curve").map(|p| (text(&p[0]), f(&p[1]))).collect();
    let (lo, hi) = (pts.iter().map(|p| p.1).fold(f64::MAX, f64::min), pts.iter().map(|p| p.1).fold(f64::MIN, f64::max));
    let xy: Vec<String> = pts.iter().enumerate().map(|(i, p)| format!("{:.1},{:.1}", i as f64 / (pts.len().max(2) - 1) as f64 * 1000.0, 260.0 - (p.1 - lo) / (hi - lo).max(1.0) * 240.0)).collect();
    let b = &t["bench"];
    let line = if b.is_object() { format!("<br>holding {} over the same span {:+.1}% a year (drawdown {:.0}%) · deposit {:+.1}% a year", html(text(&b["hold"]["name"])), f(&b["hold"]["cagr_pct"]), f(&b["hold"]["mdd_pct"]), f(&b["cash"]["cagr_pct"])) } else { String::new() };
    let cards: String = [
        ("Final capital", usd(&t["final_usd"]), format!("start {} · {} ~ {}", usd(&t["begin_usd"]), text(&t["start"]), text(&t["end"]))),
        ("Net P&L", usd(&t["pnl_usd"]), format!("total {:+.1}% · per year {:+.1}%", f(&t["total_pct"]), f(&t["cagr_pct"])) + &line),
        ("Max drawdown", format!("{:.1}%", f(&t["mdd_pct"])), format!("bottom {} · longest recovery {} days", text(&t["mdd_bottom"]), t["longest_underwater_days"])),
        ("Sharpe / Calmar", format!("{} / {}", raw(&t["sharpe"]), raw(&t["calmar"])), format!("positive months {}/{} · worst month {} ({})", t["pos_months"], t["months"], usd(&t["worst_month_usd"]), text(&t["worst_month"]))),
    ].iter().map(|(k, v, sub)| format!("<div class=\"card\"><div class=\"k\">{k}</div><div class=\"v\">{v}</div><div class=\"s\">{sub}</div></div>")).collect();
    let yr: String = list("yearly").map(|y| format!("<tr><td>{}</td>{}{}{}{}</tr>", y["year"], pn(&y["crypto"], "$"), wallets.iter().map(|k| pn(&y[k], "$")).collect::<String>(), pn(&y["total"], "$"), pn(&y["total_pct"], "%"))).collect();
    let years: BTreeSet<&String> = list("engines").flat_map(|r| r["yearly"].as_object().into_iter().flat_map(|m| m.keys())).collect();
    let label = |k: &str| html(name(k));
    let eng: String = list("engines").map(|r| { let e = text(&r["engine"]); format!(
        "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}%</td>{}<td>{}</td>{}{}{}{}<td>{}</td>{}{}{}{}<td>{}</td><td>{}</td><td>{}</td></tr>",
        label(e), text(&r["first"]), r["trades"], r["win_pct"], pn(&r["pnl_usd"], "$"), or_dash(&r["pf"]), pn(&r["avg_pct"], "%"), pn(&r["median_pct"], "%"), pn(&r["avg_win_pct"], "%"), pn(&r["avg_loss_pct"], "%"), or_dash(&r["payoff"]),
        pn(&r["worst_pct"], "%"), pn(&r["cagr_pct"], "%"), versus(r), pn(&r["max_dd_usd"], "$"), r["max_consec_loss"], raw(&r["avg_hold_days"]), record(s, e)) }).collect();
    let engy: String = list("engines").map(|r| format!("<tr><td>{}</td>{}</tr>", label(text(&r["engine"])), years.iter().map(|y| pn(&r["yearly"][*y], "$")).collect::<String>())).collect();
    let coin = "Coin engines (realised P&L)".to_string();
    let wal: String = std::iter::once((&coin, c)).chain(wallets.iter().map(|k| (k, &s["equity"][k]))).map(|(k, v)| format!(
        "<tr><td>{}</td><td>{} ~ {}</td><td>{}</td>{}{}{}{}<td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
        label(k), text(&v["start"]), text(&v["end"]), usd(&v["final_usd"]), pn(&v["pnl_usd"], "$"), pn(&v["cagr_pct"], "%"), versus(v), pn(&v["mdd_pct"], "%"), raw(&v["sharpe"]), v["trades"], usd(&v["interest_usd"]), record(s, k))).collect();
    let val = |x: &str| x.parse::<f64>().map_or(Value::Null, Value::from);
    let hrows: String = hist.iter().map(|r| format!("<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td>{}{}{}<td>{}</td></tr>", r[0], html(&r[1]), html(&r[2]), usd(&val(&r[3])), pn(&val(&r[4]), "$"), pn(&val(&r[5]), "%"), pn(&val(&r[6]), "%"), r[7])).collect();
    let gallery: String = records.iter().map(|k| { let p = html(text(&s["records"][k]["png"])); format!("<a href=\"{p}\"><img src=\"{p}\" alt=\"{} chart\" style=\"width:100%;border-radius:8px;background:#fff\"></a>", label(k)) }).collect();
    let mut out = include_str!("page.html").replace("@notes@", NOTES);
    for (k, v) in [("date", text(&s["date"]).into()), ("commit", html(text(&s["commit"]))), ("config", html(text(&s["config_hash"]))), ("cards", cards), ("xy", xy.join(" ")), ("hi", usd(&hi.into())), ("lo", usd(&lo.into())),
                   ("from", pts.first().map_or("", |p| p.0).into()), ("to", pts.last().map_or("", |p| p.0).into()), ("wallets", wallets.iter().map(|k| format!("{} {}", label(k), usd(&s["equity"][k]["wallet_usd"]))).collect::<Vec<_>>().join(" · ")), ("start", text(&t["start"]).into()),
                   ("eqh", wallets.iter().map(|k| format!("<th>{}</th>", label(k))).collect()), ("yr", yr), ("wal", wal), ("eng", eng), ("years", years.iter().map(|y| format!("<th>{y}</th>")).collect()), ("engy", engy), ("gallery", gallery), ("hrows", hrows)] {
        out = out.replace(&format!("@{k}@"), &v);
    }
    out
}

// ── charts ──
/// Distance of the grid lines: 1, 2, 2.5 or 5 ×10^k giving at most n steps.
fn step(range: f64, n: f64) -> f64 {
    let base = 10f64.powf((range / n).max(1e-9).log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * base).find(|s| range / s <= n).unwrap_or(10.0 * base)
}
fn ticks(lo: f64, hi: f64, n: f64) -> Vec<f64> { let s = step(hi - lo, n); (0..=n as usize + 1).map(|i| ((lo / s).ceil() + i as f64) * s).filter(|v| *v <= hi).collect() }

/// Top = value (equity or running profit), bottom = drawdown %. t = microseconds. base = what the zero line and drawdown rest on (0 for an equity curve, the starting capital for running profit). years = (year, its first time).
pub fn chart(title: &str, ylab: &str, c: &[(i64, f64)], base: f64, years: &[(String, i64)]) -> String {
    const X: (f64, f64) = (82.0, 960.0);
    let (a, z) = (c[0].0 as f64, c[c.len() - 1].0 as f64);
    let (l, r) = (a - (z - a) * 0.05, z + (z - a).max(1.0) * 0.05);
    let x = |t: f64| X.0 + (t - l) / (r - l) * (X.1 - X.0);
    let mut top = f64::MIN;
    let dd: Vec<f64> = c.iter().map(|p| { top = top.max(p.1 + base); ((p.1 + base) / top - 1.0) * 100.0 }).collect();
    let zero = if base == 0.0 { c[0].1 } else { 0.0 };
    let mut out = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"990\" height=\"506\" viewBox=\"0 0 990 506\" font-family=\"AppleGothic, sans-serif\" font-size=\"14\"><rect width=\"990\" height=\"506\" fill=\"#fff\"/><text x=\"521\" y=\"30\" text-anchor=\"middle\" font-size=\"15\">{}</text>", html(title));
    for (vals, name, y0, y1, n) in [(c.iter().map(|p| p.1).collect::<Vec<_>>(), ylab, 39.0, 337.0, 5.0), (dd, "drawdown %", 361.0, 460.0, 3.0)] {
        let low = name == "drawdown %";
        let (mut lo, mut hi) = vals.iter().fold(if low { (0.0, 0.0) } else { (zero, zero) }, |(a, b): (f64, f64), v| (a.min(*v), b.max(*v)));
        let pad = ((hi - lo) * 0.05).max(1e-6);
        (lo, hi) = (lo - pad, hi + pad);
        let y = |v: f64| y1 - (v - lo) / (hi - lo) * (y1 - y0);
        for v in ticks(lo, hi, n) { out += &format!("<path d=\"M{} {:.1}H{}\" stroke=\"#ddd\"/><text x=\"74\" y=\"{:.1}\" text-anchor=\"end\">{}</text>", X.0, y(v), X.1, y(v) + 5.0, crate::text::round(v, 2)) }
        for (label, t) in years.iter().filter(|q| (l..=r).contains(&(q.1 as f64))) {
            out += &format!("<path d=\"M{:.1} {y0}V{y1}\" stroke=\"#ddd\"/>", x(*t as f64));
            if low { out += &format!("<text x=\"{:.1}\" y=\"{:.1}\" text-anchor=\"middle\">{label}</text>", x(*t as f64), y1 + 20.0) }
        }
        let pts: Vec<String> = c.iter().zip(&vals).map(|(p, v)| format!("{:.1},{:.1}", x(p.0 as f64), y(*v))).collect();
        out += &if low { format!("<polygon fill=\"#e5484d\" fill-opacity=\"0.5\" points=\"{:.1},{:.1} {} {:.1},{:.1}\"/>", x(a), y(0.0), pts.join(" "), x(z), y(0.0)) }
                else { format!("<path d=\"M{} {:.1}H{}\" stroke=\"#888\"/><polyline fill=\"none\" stroke=\"#2f6fdf\" stroke-width=\"2\" points=\"{}\"/>", X.0, y(zero), X.1, pts.join(" ")) };
        let mid = (y0 + y1) / 2.0;
        out += &format!("<rect x=\"{}\" y=\"{y0}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#000\"/><text x=\"22\" y=\"{mid}\" text-anchor=\"middle\" transform=\"rotate(-90 22 {mid})\">{}</text>", X.0, X.1 - X.0, y1 - y0, html(name));
    }
    out + "</svg>"
}

/// Notes about the private strategies at the end of "When reading this" — none without the private part.
#[cfg(private)]
use crate::private::SETTLE_NOTES as NOTES;
#[cfg(not(private))]
const NOTES: &str = "";
