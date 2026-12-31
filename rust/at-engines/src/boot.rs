//! `at-bot spec` — makes the engine specs from config.yaml (M102.1 ②). Either one set for a replay, or all specs of operation + what a start needs with them (first wallets, clearing up engines that are off, pause table, roster).
use crate::inputs::replay;
use crate::s;
use crate::spec::{lost, plans, read_json, under, Place, Plan, Rules, World, NOT_LISTED};
use at_runtime::direct::{curl_big, num, Fetch};
use at_runtime::ledger::{now_s, Ledger};
use at_runtime::registry::Seat;
use at_runtime::replay::Res;
use at_runtime::yaml;
use serde_json::{json, Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

/// Wallet for manual paper orders (virtual) — user decision 12-23. Changing it = the user.
const MANUAL_USD: f64 = 500.0;

pub fn command(a: &HashMap<String, String>) -> Res<()> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let num = |k: &str| -> Res<f64> { get(k)?.parse().map_err(|_| format!("--{k} is epoch seconds")) };
    let (config, data, out) = (PathBuf::from(get("config")?), PathBuf::from(get("data")?), PathBuf::from(get("out")?));
    let cfg = if config.extension().is_some_and(|x| x == "json") { read_json(&config)? } else { yaml::config(&config)? };      // json = a config whose values the caller has changed
    if a.contains_key("strategy") {
        let v = replay(&cfg, &data, &get("strategy")?, num("start")?, num("end")?, now_s())?;
        return std::fs::write(&out, format!("{v}\n")).map_err(|e| format!("{}: {e}", out.display()));
    }
    let mode = std::env::var("TRADING_MODE").ok().or_else(|| cfg["mode"].as_str().map(String::from)).unwrap_or("mock".into());      // when nothing is written it is taken as not paper — `live` below refuses that
    let (said, bad) = live(&cfg, &mode, &data, &out, a.get("specs-only").is_some_and(|x| x == "true"), curl_big, now_s())?;
    for s in said { println!("{s}") }
    if bad.is_empty() { Ok(()) } else { Err(bad.join("\nerror: ")) }
}

/// Operation: for each engine the first wallet → spec file, clearing up engines that are off, pause table and roster. Returns (what was done, errors).
/// With a fault in the config as a whole nothing is written. An error of one engine is only that engine's — its old spec stays and the others go on.
/// files_only = writes only the spec files (opens no ledger or wallet, clears up nothing) — into another folder, to compare with the present ones.
pub fn live(cfg: &Value, mode: &str, data: &Path, out: &Path, files_only: bool, get: Fetch, now: f64) -> Res<(Vec<String>, Vec<String>)> {
    if mode != "paper" { return Err(format!("mode {mode}: only paper-trading specs are made")) }
    let all = plans(cfg)?;
    let (mut said, mut bad, mut failed) = (vec![], lost(cfg), BTreeSet::new());      // a switched-on section without its strategy is told; the engines that are there go on
    let sum: f64 = all.iter().map(|p| p.weight).sum();
    if sum > 1.02 { said.push(format!("note: the weights add up to {sum:.3} — more than the capital is given out")) }
    let place = Place::Live(Rules { binance: binance(get), okx: okx(get) });
    let w = World { cfg, data, place: &place, now_us: (now * 1e6) as i64 };
    let db = |k: &str, d: &str| match &cfg["data"][k] { Value::Null => under(data, d), v => under(data, v.as_str().ok_or_else(|| format!("config data.{k}: must be text ({v})"))?) };
    let ledger = if files_only { None } else { Some(Ledger::open(&db("trades_db", "data/trades.db")?, &db("paper_state_db", "data/paper_state.db")?)?) };
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    for p in &all {
        let path = out.join(format!("{}.spec.json", p.name));
        let made = w.spec(p).and_then(|mut v| {
            if let Some(l) = &ledger { said.extend(first_wallet(&w, p, &v, l, get, path.exists()).map_err(|e| format!("{}: {e}", p.name))?) }
            v["runtime"] = json!("rust");
            for (sym, _) in v["perps"].as_object().into_iter().flatten().filter(|x| x.1["min_cost"] == json!(NOT_LISTED)) { said.push(format!("note: {}: {sym} is not in Binance's perpetual list — this symbol is not entered", p.name)) }
            Ok(v)
        });
        let v = match made {
            Ok(v) => v,
            Err(e) => {
                bad.push(e);
                failed.insert(&p.name);
                continue
            }
        };
        if put(&path, &v)? { said.push(format!("{}: spec written anew", p.name)) }
    }
    if let Err(e) = manual(&w, out) { bad.push(format!("manual paper order: {e}")) }
    let Some(l) = &ledger else { return Ok((said, bad)) };
    let mut draining = retire(out, &all.iter().map(|p| p.name.as_str()).collect(), l, &mut said, &mut bad)?;
    for p in &all { if !p.decl.aux() && p.sec.b("drain_only", false)? { draining.push(p.name.clone()) } }      // the screens show an engine set to "exits only" in the config as being wound down too
    let off = l.register(all.iter().filter(|p| !p.decl.aux()).map(|p| [&p.name, p.decl.id, &p.exchange, &p.coin, &p.interval].map(String::from)).collect(), draining)?;
    if off > 0 { said.push(format!("pause table: {off} engines that are not in the config switched off")) }
    // a row marked failed = a stock engine whose spec could not be made and that cannot run on its old spec and wallet either (called sound without a wallet, the parity check would see 0 differences). The others go on with their old spec
    let runs = |p: &Plan| -> Res<bool> { Ok(out.join(format!("{}.spec.json", p.name)).exists() && read_json(&under(data, &p.state_path()?)?).is_ok_and(|w| w["initial_capital"].is_number())) };      // a wallet that cannot be read = it cannot run
    l.write_roster(all.iter().map(|p| Ok(Seat { failed: p.decl.aux() && failed.contains(&p.name) && !runs(p)?,
        name: p.name.clone(), strategy: p.decl.id.into(), aux: p.decl.aux(), state_path: if p.decl.aux() { Some(p.state_path()?) } else { None }, interval: p.interval.clone(), label: p.decl.label.into(),
        legs: format!("[{}]", p.decl.legs.iter().map(|(r, v, m)| format!(r#"{{"role": "{r}", "venue": "{v}", "market": "{m}"}}"#)).collect::<Vec<_>>().join(", ")),
    })).collect::<Res<_>>()?)?;
    Ok((said, bad))
}

/// Temporary file → rename, only when the content changed. Compared by value — rewriting an old file that differs only in spaces or field order would restart a running engine.
fn put(path: &Path, v: &Value) -> Res<bool> {
    if read_json(path).is_ok_and(|old| old == *v) { return Ok(false) }      // an old file that is missing or broken = write it anew
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, v.to_string()).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

/// First wallets an engine cannot make itself. When a wallet that should be there has vanished it is not made anew — that would wipe out holdings and P&L.
fn first_wallet(w: &World, p: &Plan, v: &Value, l: &Ledger, get: Fetch, had_spec: bool) -> Res<Option<String>> {
    if let Some(f) = p.st.first_wallet { return f(w, p, v, l, get, had_spec) }      // wallets an engine cannot make itself (a two-market engine's three, the stock wallet file) — registration `first_wallet`
    // the engine makes its first wallet from the seed — stop first if a wallet in use has vanished
    let k = s(v, "wallet_key")?;
    if l.state(&k)?.is_none() && used(l, &p.name, v)? { Err(format!("there were trades or holdings but the wallet entry {k} is gone — not made anew")) } else { Ok(None) }
}

/// Has this engine ever used its wallet (the engine looks at the same thing at start and stops by itself — restore in replay.rs), or is money in transit.
pub(crate) fn used(l: &Ledger, name: &str, v: &Value) -> Res<bool> { Ok(l.used(name, &s(v, "since")?)? || moving(l, v)) }
/// Rebalancing buys and sends coins while nothing is held — stopping it halfway leaves those coins behind. When the state cannot be read it counts as sending.
fn moving(l: &Ledger, v: &Value) -> bool { v["rebalance"]["slot"].as_str().is_some_and(|s| l.strategy_state(s).map_or(true, |x| x.is_some_and(|x| x.get("tx_id").is_some()))) }

/// Takes back the spec of an engine that has left the config — left there, it would go on trading by the old spec. With holdings or money in transit it only closes and finishes (window ends in 1970), else it rests. Returns the engines with something left.
fn retire(out: &Path, on: &BTreeSet<&str>, l: &Ledger, said: &mut Vec<String>, bad: &mut Vec<String>) -> Res<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?.map(|x| Ok(x.map_err(|e| format!("{}: {e}", out.display()))?.file_name().to_string_lossy().strip_suffix(".spec.json").map(String::from))).collect::<Res<Vec<_>>>()?.into_iter().flatten().filter(|n| !on.contains(n.as_str())).collect();
    names.sort();
    let mut left = vec![];
    for n in names {
        let path = out.join(format!("{n}.spec.json"));
        let mut v = match read_json(&path) { Ok(v) if v.is_object() => v, Ok(_) => { bad.push(format!("{}: not a spec", path.display())); continue } Err(e) => { bad.push(e); continue } };      // one broken file does not keep the rest from being taken down
        let status = out.join(format!("{n}.status.json"));
        // the last status file of a resting engine is removed — left there, the screens would go on counting it as a stopped engine. A missing one was removed already
        let gone = |p: &Path| match std::fs::remove_file(p) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", p.display())), _ => Ok(()) };
        if v["runtime"] != "rust" { gone(&status)?; continue }
        let held = l.open_symbols(&n)?.len();
        let moving = moving(l, &v);
        if held > 0 || moving { v["window"] = json!([null, 0.0]) } else { v["runtime"] = json!("python") }      // means resting (any value but rust) — the old name that is already in the files is kept
        if put(&path, &v)? { said.push(format!("engine switched off in the config {n}: {}", if held > 0 || moving { format!("{held} held{} — no new entries, only closing and finishing", if moving { " · money in transit" } else { "" }) } else { "rests".into() })) }
        if held > 0 || moving { left.push(n) } else { gone(&status)? }
    }
    Ok(left)
}

/// Folder for manual paper orders: two empty ledger files → the spec. Its own ledger and wallet, so it does not mix with the strategies' capital, limits and results. The ledger files are made here first because the screen (an ordinary user) has to write requests, while rustbot runs as root.
fn manual(w: &World, out: &Path) -> Res<()> {
    let Some(v) = w.manual(MANUAL_USD)? else { return Ok(()) };
    let d = out.parent().unwrap_or(Path::new("")).join("manual");
    let e = |x: std::io::Error| format!("{}: {x}", d.display());
    std::fs::create_dir_all(&d).map_err(e)?;
    for f in ["trades.db", "paper_state.db"] { std::fs::OpenOptions::new().append(true).create(true).open(d.join(f)).map_err(e)?; }
    put(&d.join("manual.spec.json"), &v).map(|_| ())
}

/// Fewer trading perpetuals than this are taken for an incomplete answer (12-26 = about 600) — a missing symbol would count as "not listed" and silently stop its entries.
const LISTED_MIN: usize = 100;
/// Order rules of all Binance USDT perpetuals: symbol → {digits decimals of the quantity, min_cost smallest order amount, trading}.
fn binance(get: Fetch) -> Res<Map<String, Value>> {
    let v = get("https://fapi.binance.com/fapi/v1/exchangeInfo")?;
    let m = listed("Binance", &v, v["symbols"].as_array().into_iter().flatten().filter(|s| s["contractType"] == "PERPETUAL" && s["quoteAsset"] == "USDT").map(|s| {
        let min = match s["filters"].as_array().into_iter().flatten().find(|f| f["filterType"] == "MIN_NOTIONAL" || f["filterType"] == "NOTIONAL") { Some(f) => num(f.get("notional").unwrap_or(&f["minNotional"])).filter(|x| *x >= 0.0)?, None => return None };
        Some((s["symbol"].as_str()?.into(), json!({"digits": s["quantityPrecision"].as_i64().filter(|d| (0..=12).contains(d))?, "min_cost": min, "trading": s["status"] == "TRADING"})))
    }))?;
    let n = m.values().filter(|r| r["trading"] == true).count();
    if n < LISTED_MIN { Err(format!("Binance's perpetual list has only {n} — counted as unreadable")) } else { Ok(m) }
}
/// OKX USDT perpetuals: symbol → {step quantity step, min_base smallest quantity (coins), min_cost}. The exchange gives both in contracts → times the contract size to get coins (user decision 3, 12-27 — before that the step was not multiplied and ETH was ten times too coarse).
/// Rows with an empty number or one ≤ 0 (not listed yet) are left out — if a symbol in use is missing, the spec of that engine stops because the symbol information lacks it.
fn okx(get: Fetch) -> Res<Map<String, Value>> {
    let v = get("https://www.okx.com/api/v5/public/instruments?instType=SWAP")?;
    if v["code"] != "0" { return Err(format!("OKX symbol list: the exchange answered with an error (code {} {})", v["code"], v["msg"])) }      // a rejection too comes as HTTP 200 with an empty list
    let pos = |x: &Value| num(x).filter(|x| *x > 0.0);
    listed("OKX", &v, v["data"].as_array().into_iter().flatten().filter_map(|s| s["instId"].as_str()?.strip_suffix("-USDT-SWAP").map(|c| (c, s))).map(|(c, s)| {
        let one = pos(&s["ctVal"])?;
        Some((format!("{c}USDT"), json!({"step": pos(&s["lotSz"])? * one, "min_cost": 0.0, "min_base": pos(&s["minSz"])? * one})))
    }).filter(Option::is_some))
}
/// An empty list or a row of another shape is an error — passed over, that symbol would count as "not listed" and silently stop its entries.
fn listed(at: &str, v: &Value, rows: impl Iterator<Item = Option<(String, Value)>>) -> Res<Map<String, Value>> {
    let m = rows.collect::<Option<Map<_, _>>>().ok_or_else(|| format!("{at} the symbol list has another shape"))?;
    if m.is_empty() { Err(format!("{at} the symbol list is empty{}", if v["code"].is_null() { String::new() } else { format!(" (code {} {})", v["code"], v["msg"]) })) } else { Ok(m) }
}
