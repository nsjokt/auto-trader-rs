//! 운영 엔진 결산 — 매매하는 그 Rust 엔진(at-bot replay)을 과거 전 기간 돌려 손익·낙폭을 모은다.
//!   reports/settlement/<날짜>.json   그날 요약 · <날짜>/ 거래 표(CSV)와 차트(PNG)
//!   reports/settlement_history.csv   날짜마다 한 묶음 — 같은 날 다시 돌리면 그날 줄을 바꾼다
//!   reports/settlement.html          화면 /settlement
//! 코인 지갑 = 실현 손익 기준(보유 중 평가손 없음) · 주식 지갑 현금 이자 = 지금 설정 금리 고정.
pub mod calc;
pub mod feed;
pub mod render;
pub mod run;

use crate::text::{cell, csv, json as py_json, meta, num, round};
use crate::{replace, sh_in, Res};
use at_engines::spec::{days, iso_day, read_json};
use at_runtime::replay::{iso_naive, parse_iso};
use calc::Curve;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;

pub const DAY_US: i64 = 86_400_000_000;

pub struct Trade { pub engine: String, pub symbol: String, pub opened: i64, pub closed: i64, pub pnl: f64, pub size: f64, row: Value }

/// 화면 표시용 이름(/app/engines 와 같은 말).
pub fn name(k: &str) -> &str {
    if let Some(d) = at_engines::registry::find(k).map(|s| &s.decl).filter(|d| d.aux()) { return d.label }
    at_engines::registry::strategies().iter().flat_map(|s| s.labels).find(|x| x.0 == k).map_or(k, |x| x.1)
}
/// 결산하는 전략 = 켜진 것만(설정에서 끄면 재생 명세가 거부한다). (코인, 주식), 선언 순서.
pub fn strategies(cfg: &Value) -> Res<(Vec<&'static str>, Vec<&'static str>)> {
    let (on, lost) = (at_engines::spec::plans(cfg)?, at_engines::spec::lost(cfg));
    if !lost.is_empty() { return Err(lost.join(" · ")) }      // a settlement without it would look complete
    let ids = |aux: bool| at_engines::registry::strategies().iter().map(|s| &s.decl).filter(|d| d.aux() == aux && on.iter().any(|p| p.decl.id == d.id)).map(|d| d.id).collect();
    Ok((ids(false), ids(true)))
}

pub fn trade(row: &Value) -> Res<Trade> {
    let s = |k: &str| row[k].as_str().ok_or_else(|| format!("a trade has no {k}: {row}"));
    let f = |k: &str| row[k].as_f64().ok_or_else(|| format!("a trade has no {k}: {row}"));
    Ok(Trade { engine: s("engine")?.into(), symbol: s("symbol")?.into(), opened: parse_iso(s("opened_at")?)?, closed: parse_iso(s("closed_at")?)?, pnl: f("pnl_usd")?, size: f("size_usd")?, row: row.clone() })
}

/// 거래 표의 줄(닫힌 시각 · 엔진 순): (엔진, 누적에 쓸 시각과 손익, 쉼표 줄).
fn table(t: &[Trade]) -> Res<Vec<(&str, i64, f64, String)>> {
    let mut out = vec![];
    for x in t {
        let r = &x.row;
        let m = match &r["metadata"] { Value::String(s) => meta(s)?, Value::Object(m) => m.clone(), _ => Map::new() };
        let first = |ks: &[&str]| ks.iter().filter_map(|k| m.get(*k)?.as_str()).find(|s| !s.is_empty()).unwrap_or("").to_string();
        let f = |v: Option<f64>| v.map_or(String::new(), num);
        let at = |k: &str| r[k].as_str().unwrap_or("").to_string();
        let cells = [x.engine.clone(), name(&x.engine).into(), x.symbol.clone(), first(&["side", "direction", "mode"]), at("opened_at"), at("closed_at"),
            num(round((x.closed - x.opened) as f64 / DAY_US as f64, 2)), num(round(x.size, 2)), num(round(x.pnl, 4)), f((x.size != 0.0).then(|| round(x.pnl / x.size * 100.0, 3))),
            first(&["reason", "exit_reason"]), f(m.get("funding_usd").and_then(Value::as_f64)), f(r["capital_after"].as_f64()), py_json(&Value::Object(m.clone()))];
        out.push((x.engine.as_str(), x.closed, round(x.pnl, 4), cells.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",")));
    }
    out.sort_by(|a, b| (a.1, a.0).cmp(&(b.1, b.0)));
    Ok(out)
}
const HEAD: &str = "engine,name,symbol,side,opened_at,closed_at,hold_days,size_usd,pnl_usd,pnl_pct,exit_reason,funding_usd,capital_after,metadata\n";

/// 그날 폴더에 거래 표와 차트를 남긴다 → {이름: {csv, png}} 와 그 순서.
fn archive(reports: &Path, day: &str, t: &[Trade], eq: &[(String, Curve, Value)], states: &[Value]) -> Res<(Value, Vec<String>)> {
    let dir = reports.join("settlement").join(day);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let rows = table(t)?;
    replace(&dir.join("trades_crypto.csv"), &(HEAD.to_string() + &rows.iter().map(|r| r.3.clone() + "\n").collect::<String>()))?;
    let mut by: BTreeMap<&str, Vec<_>> = BTreeMap::new();
    for r in &rows { by.entry(r.0).or_default().push(r) }
    let years: Vec<(String, i64)> = (2010..2100).map(|y| Ok((y.to_string(), days(&format!("{y}-01-01"))? * DAY_US))).collect::<Res<_>>()?;
    let mut art = vec![];
    for (e, g) in &by {
        replace(&dir.join(format!("trades_{e}.csv")), &(HEAD.to_string() + &g.iter().map(|r| r.3.clone() + "\n").collect::<String>()))?;
        let mut sum = 0.0;
        let c: Curve = g.iter().map(|r| { sum += r.2; (r.1, sum) }).collect();
        let title = format!("{} — realised P&L so far ({} trades, final {}{}$)", name(e), g.len(), if sum < 0.0 { "-" } else { "+" }, crate::text::comma(sum, 0));
        art.push((e.to_string(), render::chart(&title, "P&L so far ($)", &c, calc::WALLET, &years)));
    }
    for ((k, c, more), st) in eq.iter().zip(states) {
        let rows = st["trades"].as_array().ok_or_else(|| format!("{k}: no order list"))?;
        let head: Vec<&String> = rows.first().and_then(Value::as_object).map(|m| m.keys().collect()).unwrap_or_default();
        let line = |r: &Value| head.iter().map(|h| match &r[*h] { Value::String(s) => cell(s), v => v.as_f64().map_or(String::new(), num) }).collect::<Vec<_>>().join(",") + "\n";
        replace(&dir.join(format!("trades_{k}.csv")), &(head.iter().map(|h| h.as_str()).collect::<Vec<_>>().join(",") + "\n" + &rows.iter().map(line).collect::<String>()))?;
        let c: Curve = c.iter().map(|x| (x.0 * DAY_US, x.1)).collect();
        art.push((k.clone(), render::chart(&format!("{} — equity curve (start ${})", name(k), crate::text::comma(more["wallet_usd"].as_f64().unwrap_or(0.0), 0)), "capital ($)", &c, 0.0, &years)));
    }
    draw(&dir, &art)?;
    let links = art.iter().map(|(k, _)| (k.clone(), json!({"csv": format!("settlement/{day}/trades_{k}.csv"), "png": format!("settlement/{day}/{k}.png")}))).collect::<Map<_, _>>();
    Ok((Value::Object(links), art.into_iter().map(|x| x.0).collect()))
}
/// 그림(SVG)을 맥의 sips 로 PNG 로 — 화면 서버가 .png 만 내준다.
fn draw(dir: &Path, art: &[(String, String)]) -> Res<()> {
    let tmp = dir.join(".draw");
    let io = |e: std::io::Error| format!("chart: {e}");
    std::fs::create_dir_all(&tmp).map_err(io)?;
    let mut cmd = std::process::Command::new("sips");
    cmd.args(["-s", "format", "png"]);
    for (k, svg) in art { let f = tmp.join(format!("{k}.svg")); std::fs::write(&f, svg).map_err(io)?; cmd.arg(f); }
    crate::run(cmd.arg("--out").arg(&tmp))?;
    for (k, _) in art { std::fs::rename(tmp.join(format!("{k}.png")), dir.join(format!("{k}.png"))).map_err(io)? }
    std::fs::remove_dir_all(&tmp).map_err(io)
}

/// 직전 결산과 견줘 누적 손익이 20% 넘게(그리고 $200 넘게) 달라진 줄. 하루이틀 새 거래로는 그만큼 안 움직인다 → 자료·계산이 바뀐 것(12-23 배당 이중 계산 +48% 를 이틀 동안 아무도 몰랐다).
pub fn jumps(hist: &[Vec<String>], day: &str) -> Vec<String> {
    let Some(last) = hist.iter().map(|r| r[0].as_str()).filter(|d| *d < day).max() else { return vec![] };
    let at = |d: &str, k: &str| hist.iter().find(|r| r[0] == d && r[3] == k).and_then(|r| r[5].parse::<f64>().ok());
    hist.iter().filter(|r| r[0] == day).filter_map(|r| { let (a, b) = (at(last, &r[3])?, r[5].parse::<f64>().ok()?); let usd = |v: f64| format!("${}{}", if v < 0.0 { "-" } else { "" }, crate::text::comma(v, 0));
        ((b - a).abs() > (0.2 * a.abs()).max(200.0)).then(|| format!("{}: {} → {}", name(&r[3]), usd(a), usd(b))) }).collect()
}

const HIST: &str = "date,commit,config,scope,final_usd,pnl_usd,cagr_pct,mdd_pct,sharpe,trades";
fn write(reports: &Path, s: &Value, wallets: &[String], records: &[String]) -> Res<Vec<String>> {
    let day = s["date"].as_str().unwrap_or("");
    let h = reports.join("settlement_history.csv");
    let old = match std::fs::read_to_string(&h) { Ok(t) => csv(&t), Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![], Err(e) => return Err(format!("{}: {e}", h.display())) };
    if old.first().is_some_and(|r| r.join(",") != HIST) || old.iter().any(|r| r.len() != 10) { return Err(format!("{}: the columns of the history table differ — not written over", h.display())) }
    let mut hist: Vec<Vec<String>> = old.into_iter().skip(1).filter(|r| r[0] != day).collect();
    let row = |k: &str, v: &Value, all: bool| -> Vec<String> {
        let f = |c: &str| if all || c == "pnl_usd" || c == "trades" { v[c].as_f64().map_or(String::new(), num) } else { String::new() };
        [day.into(), s["commit"].as_str().unwrap_or("").into(), s["config_hash"].as_str().unwrap_or("").into(), k.into(), f("final_usd"), f("pnl_usd"), f("cagr_pct"), f("mdd_pct"), f("sharpe"), f("trades")].into()
    };
    hist.extend([row("total", &s["total"], true), row("crypto", &s["crypto"], true)]);
    hist.extend(wallets.iter().map(|k| row(k, &s["equity"][k], true)));
    hist.extend(s["engines"].as_array().into_iter().flatten().map(|e| row(e["engine"].as_str().unwrap_or(""), e, false)));
    let mut total: Vec<Vec<String>> = hist.iter().filter(|r| r[3] == "total").map(|r| [&r[0..3], &r[4..9]].concat()).collect();
    total.sort_by(|a, b| b[0].cmp(&a[0]));
    replace(&reports.join(format!("settlement/{day}.json")), &serde_json::to_string_pretty(s).map_err(|e| e.to_string())?)?;
    replace(&h, &(HIST.to_string() + "\n" + &hist.iter().map(|r| r.iter().map(|c| cell(c)).collect::<Vec<_>>().join(",") + "\n").collect::<String>()))?;
    replace(&reports.join("settlement.html"), &render::page(s, wallets, records, &total))?;
    Ok(jumps(&hist, day))
}

/// 그냥 보유할 때의 일별 값. 코인 = 바이낸스 현물 일봉 종가(그 앞은 1시간봉의 그날 마지막 값) · SPY = 배당 조정가(배당 파일을 또 더하면 두 번 센다).
fn price(data: &Path, k: &str) -> Res<Curve> {
    let d = data.join("ohlcv");
    let f = d.join(if k == "SPY" { "SPY_1d.parquet".into() } else { format!("{k}USDT_1d.parquet") });
    if !f.exists() { println!("⚠️ {}: missing — no comparison with simply holding {k}", f.display()); return Ok(vec![]) }
    let read = |f: &Path| -> Res<BTreeMap<i64, f64>> {
        let mut c = at_runtime::data::read_cols(f, &["open_time", "close"])?.into_iter();
        let (Some(t), Some(v)) = (c.next(), c.next()) else { return Err(format!("{}: no column", f.display())) };
        let mut rows: Vec<(i64, f64)> = t.i()?.into_iter().zip(v.f()?).filter(|x| !x.1.is_nan()).collect();
        rows.sort_by_key(|x| x.0);
        Ok(rows.into_iter().map(|(t, v)| (t.div_euclid(1000 * DAY_US), v)).collect())
    };
    let mut day = read(&f)?;
    let h = d.join(format!("{k}USDT_1h.parquet"));
    if h.exists() { let first = day.keys().next().copied().unwrap_or(i64::MAX); day.extend(read(&h)?.into_iter().filter(|x| x.0 < first)) }
    Ok(day.into_iter().collect())
}

pub fn sha1(bytes: &[u8]) -> Res<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut p = Command::new("shasum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("shasum: {e}"))?;
    p.stdin.take().ok_or("shasum: no input")?.write_all(bytes).map_err(|e| format!("shasum: {e}"))?;
    let o = p.wait_with_output().map_err(|e| format!("shasum: {e}"))?;
    let h: String = String::from_utf8_lossy(&o.stdout).chars().take(40).collect();
    if o.status.success() && h.len() == 40 { Ok(h) } else { Err("shasum failed".into()) }
}

/// Wallet size of a stock strategy = the config value. Replayed and added up with the same money as in paper trading.
pub fn wallet(cfg: &Value, k: &str) -> Res<f64> { cfg["equity"][k]["initial_capital_usd"].as_f64().filter(|w| *w > 0.0 && w.is_finite()).ok_or_else(|| format!("config equity.{k}.initial_capital_usd: not positive")) }

/// 재생 결과(raw) → 요약·거래 표·화면. now = 지금(초), day = 결산 날짜(UTC).
pub fn collect(root: &Path, data: &Path, raw: &Path, reports: &Path, now: f64) -> Res<String> {
    let cfg = at_runtime::yaml::config(&root.join("config.yaml"))?;
    let (coins, stocks) = strategies(&cfg)?;
    let (mut t, mut open, mut eq, mut states, mut codes) = (vec![], Map::new(), vec![], vec![], std::collections::BTreeSet::new());
    for s in coins {
        let d = read_json(&raw.join(format!("{s}.json")))?;
        let rows = d["trades"].as_array().ok_or_else(|| format!("{s}: no trade list"))?;
        if rows.is_empty() { println!("⚠️ {s}: 0 trades") }
        for r in rows { t.push(trade(r)?) }
        if let Some(c) = read_json(&raw.join(format!("state/{s}.json"))).ok().and_then(|m| m["key"]["code"].as_str().map(String::from)) { codes.insert(c); }      // 표시가 없음 = 도중에 끊긴 재생이거나 옛 형식 — 아래에서 커밋을 비운다
        open.extend(d["open"].as_object().cloned().ok_or_else(|| format!("{s}: no list of holdings"))?);
    }
    for k in stocks {
        let st = read_json(&raw.join(format!("eq_{k}.json")))?;
        let c: Curve = st["equity_curve"].as_array().ok_or_else(|| format!("{k}: no equity curve"))?.iter().map(|p| Ok((days(p[0].as_str().unwrap_or(""))?, p[1].as_f64().ok_or_else(|| format!("{k}: capital is not a number {p}"))?))).collect::<Res<_>>()?;
        let more = json!({"wallet_usd": wallet(&cfg, k)?, "trades": st["trades"].as_array().map(Vec::len), "interest_usd": st["floor_income_usd"].as_f64().map(|x| round(x, 2))});
        eq.push((k.to_string(), c, more));
        states.push(st);
    }
    let mut s = calc::build(&t, &eq)?;
    let day = iso_naive((now * 1e6) as i64)[..10].to_string();
    s["date"] = json!(day);
    s["open_positions"] = Value::Object(open);
    // 재생을 만든 코드가 지금 코드일 때만 지금 커밋을 적는다 — 옛 재생으로 화면만 다시 만들면(--reuse) 옛 코드의 숫자가 새 커밋 이름으로 남는다
    s["code"] = json!(codes);
    s["commit"] = if codes.len() == 1 && codes.contains(&run::code_hash(root)?) { json!(sh_in(root, &["git", "rev-parse", "--short", "HEAD"])?.trim()) } else { println!("⚠️ these trades were not made by the code of now (code of the replay {codes:?}) — the commit field stays empty"); Value::Null };
    s["config_hash"] = json!(sha1(py_json(&cfg["strategy_weights"]).as_bytes())?[..8]);
    calc::add_bench(&mut s, &t, &cfg, |k| price(data, k))?;
    let (links, order) = archive(reports, &day, &t, &eq, &states)?;
    s["records"] = links;
    let wallets: Vec<String> = eq.iter().map(|x| x.0.clone()).collect();
    let big = write(reports, &s, &wallets, &order)?;
    if !big.is_empty() { println!("⚠️ far from the last settlement — check whether new trades are the cause or changed data or calculation: {}", big.join(" · ")) }
    let (a, z) = (s["total"]["begin_usd"].as_f64().unwrap_or(0.0), s["total"]["final_usd"].as_f64().unwrap_or(0.0));
    Ok(format!("settlement {day}: ${} → ${} · {:+.1}% a year · max drawdown {:.1}% → reports/settlement.html (screen /settlement)", crate::text::comma(a, 0), crate::text::comma(z, 0), s["total"]["cagr_pct"].as_f64().unwrap_or(0.0), s["total"]["mdd_pct"].as_f64().unwrap_or(0.0)))
}
pub fn today(now: f64) -> String { iso_day((now / 86_400.0) as i64) }
