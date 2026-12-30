//! `at-bot spec` — 엔진 명세를 config.yaml 에서 만드는 명령(M102.1 ②). 재생 명세 한 벌, 또는 운영 명세 전부 + 그에 딸린 기동 준비(첫 지갑·꺼진 엔진 거두기·정지 표·배치 목록).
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

/// 수동 모의 주문 지갑(가상) — 사용자 결정 12-23. 바꾸기 = 사용자.
const MANUAL_USD: f64 = 500.0;

pub fn command(a: &HashMap<String, String>) -> Res<()> {
    let get = |k: &str| a.get(k).cloned().ok_or_else(|| format!("--{k} is needed"));
    let num = |k: &str| -> Res<f64> { get(k)?.parse().map_err(|_| format!("--{k} is epoch seconds")) };
    let (config, data, out) = (PathBuf::from(get("config")?), PathBuf::from(get("data")?), PathBuf::from(get("out")?));
    let cfg = if config.extension().is_some_and(|x| x == "json") { read_json(&config)? } else { yaml::config(&config)? };      // json = 부른 쪽이 값을 바꾼 설정(scripts/m89/rust_replay.py)
    if a.contains_key("strategy") {
        let v = replay(&cfg, &data, &get("strategy")?, num("start")?, num("end")?, now_s())?;
        return std::fs::write(&out, format!("{v}\n")).map_err(|e| format!("{}: {e}", out.display()));
    }
    let mode = std::env::var("TRADING_MODE").ok().or_else(|| cfg["mode"].as_str().map(String::from)).unwrap_or("mock".into());      // 안 적혀 있으면 paper 가 아닌 것으로 — 아래 live 가 거부한다
    let (said, bad) = live(&cfg, &mode, &data, &out, a.get("specs-only").is_some_and(|x| x == "true"), curl_big, now_s())?;
    for s in said { println!("{s}") }
    if bad.is_empty() { Ok(()) } else { Err(bad.join("\nerror: ")) }
}

/// 운영: 엔진마다 첫 지갑 → 명세 파일, 꺼진 엔진 거두기, 정지 표·배치 목록. 반환 = (한 일, 오류).
/// 설정 전체의 잘못이면 아무것도 쓰지 않는다. 한 엔진의 오류는 그 엔진만 — 앞 명세가 그대로 남고 나머지는 진행한다.
/// files_only = 명세 파일만 쓴다(원장·지갑을 열지 않고 거두지도 않는다) — 다른 폴더에 써서 지금 것과 견줄 때.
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
    for p in &all { if !p.decl.aux() && p.sec.b("drain_only", false)? { draining.push(p.name.clone()) } }      // 설정으로 '청산만' 둔 엔진도 화면에는 청산 관리 중
    let off = l.register(all.iter().filter(|p| !p.decl.aux()).map(|p| [&p.name, p.decl.id, &p.exchange, &p.coin, &p.interval].map(String::from)).collect(), draining)?;
    if off > 0 { said.push(format!("pause table: {off} engines that are not in the config switched off")) }
    // 실패 줄 = 명세를 못 만들었고 앞 명세·지갑으로 돌지도 못하는 주식 엔진(지갑이 없는데 '정상'이면 대조 감시가 불일치 0 으로 본다). 나머지는 앞 명세로 계속 돈다
    let runs = |p: &Plan| -> Res<bool> { Ok(out.join(format!("{}.spec.json", p.name)).exists() && read_json(&under(data, &p.state_path()?)?).is_ok_and(|w| w["initial_capital"].is_number())) };      // 못 읽는 지갑 = 돌지 못한다
    l.write_roster(all.iter().map(|p| Ok(Seat { failed: p.decl.aux() && failed.contains(&p.name) && !runs(p)?,
        name: p.name.clone(), strategy: p.decl.id.into(), aux: p.decl.aux(), state_path: if p.decl.aux() { Some(p.state_path()?) } else { None }, interval: p.interval.clone(), label: p.decl.label.into(),
        legs: format!("[{}]", p.decl.legs.iter().map(|(r, v, m)| format!(r#"{{"role": "{r}", "venue": "{v}", "market": "{m}"}}"#)).collect::<Vec<_>>().join(", ")),
    })).collect::<Res<_>>()?)?;
    Ok((said, bad))
}

/// 내용이 달라졌을 때만 임시 파일 → 이름 바꾸기. 값으로 견준다 — 빈칸·칸 순서만 다른 옛 파일을 다시 쓰면 돌고 있는 엔진이 다시 뜬다.
fn put(path: &Path, v: &Value) -> Res<bool> {
    if read_json(path).is_ok_and(|old| old == *v) { return Ok(false) }      // 없거나 깨진 옛 파일 = 새로 쓴다
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, v.to_string()).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(true)
}

/// Rust 엔진이 스스로 못 만드는 첫 지갑: 김프(셋 — 원화는 지금 환율로)와 미국 주식(파일). 있어야 할 지갑이 사라진 것이면 새로 만들지 않는다 — 보유와 손익이 지워진다.
fn first_wallet(w: &World, p: &Plan, v: &Value, l: &Ledger, get: Fetch, had_spec: bool) -> Res<Option<String>> {
    if let Some(f) = p.st.first_wallet { return f(w, p, v, l, get, had_spec) }      // wallets an engine cannot make itself (a two-market engine's three, the stock wallet file) — registration `first_wallet`
    // the engine makes its first wallet from the seed — stop first if a wallet in use has vanished
    let k = s(v, "wallet_key")?;
    if l.state(&k)?.is_none() && used(l, &p.name, v)? { Err(format!("there were trades or holdings but the wallet entry {k} is gone — not made anew")) } else { Ok(None) }
}

/// 이 엔진이 지갑을 쓴 적이 있나(엔진도 띄울 때 같은 것을 보고 스스로 멈춘다 — replay.rs restore) · 이체 중인 돈이 있나.
pub(crate) fn used(l: &Ledger, name: &str, v: &Value) -> Res<bool> { Ok(l.used(name, &s(v, "since")?)? || moving(l, v)) }
/// 김프 재조정은 보유가 0 일 때 코인을 사서 보낸다 — 도중에 세우면 그 코인이 남는다. 상태를 못 읽으면 보내는 중으로 본다.
fn moving(l: &Ledger, v: &Value) -> bool { v["rebalance"]["slot"].as_str().is_some_and(|s| l.strategy_state(s).map_or(true, |x| x.is_some_and(|x| x.get("tx_id").is_some()))) }

/// 설정에서 빠진 엔진의 명세를 거둔다 — 그대로 두면 Rust 가 옛 명세로 계속 매매한다. 보유나 이체 중인 돈이 있으면 청산·마무리만(window 가 1970년에 끝남), 없으면 쉰다. 반환 = 보유나 이체가 남은 엔진.
fn retire(out: &Path, on: &BTreeSet<&str>, l: &Ledger, said: &mut Vec<String>, bad: &mut Vec<String>) -> Res<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?.map(|x| Ok(x.map_err(|e| format!("{}: {e}", out.display()))?.file_name().to_string_lossy().strip_suffix(".spec.json").map(String::from))).collect::<Res<Vec<_>>>()?.into_iter().flatten().filter(|n| !on.contains(n.as_str())).collect();
    names.sort();
    let mut left = vec![];
    for n in names {
        let path = out.join(format!("{n}.spec.json"));
        let mut v = match read_json(&path) { Ok(v) if v.is_object() => v, Ok(_) => { bad.push(format!("{}: not a spec", path.display())); continue } Err(e) => { bad.push(e); continue } };      // one broken file does not keep the rest from being taken down
        let status = out.join(format!("{n}.status.json"));
        // 쉬는 엔진의 마지막 상태 파일은 지운다 — 남으면 화면이 멈춘 엔진으로 계속 센다. 없는 것은 이미 지운 것이다
        let gone = |p: &Path| match std::fs::remove_file(p) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("{}: {e}", p.display())), _ => Ok(()) };
        if v["runtime"] != "rust" { gone(&status)?; continue }
        let held = l.open_symbols(&n)?.len();
        let moving = moving(l, &v);
        if held > 0 || moving { v["window"] = json!([null, 0.0]) } else { v["runtime"] = json!("python") }      // 쉰다는 뜻(rust 가 아닌 값) — 파일에 이미 있는 옛 이름을 그대로 쓴다
        if put(&path, &v)? { said.push(format!("engine switched off in the config {n}: {}", if held > 0 || moving { format!("{held} held{} — no new entries, only closing and finishing", if moving { " · money in transit" } else { "" }) } else { "rests".into() })) }
        if held > 0 || moving { left.push(n) } else { gone(&status)? }
    }
    Ok(left)
}

/// 수동 모의 주문 폴더: 빈 원장 파일 둘 → 명세. 원장·지갑이 따로라 전략 자본·한도·성적과 섞이지 않는다. 원장 파일을 여기서 먼저 만드는 까닭 = 화면(일반 사용자)이 요청 줄을 써야 하는데 rustbot 은 root 로 돈다.
fn manual(w: &World, out: &Path) -> Res<()> {
    let Some(v) = w.manual(MANUAL_USD)? else { return Ok(()) };
    let d = out.parent().unwrap_or(Path::new("")).join("manual");
    let e = |x: std::io::Error| format!("{}: {x}", d.display());
    std::fs::create_dir_all(&d).map_err(e)?;
    for f in ["trades.db", "paper_state.db"] { std::fs::OpenOptions::new().append(true).create(true).open(d.join(f)).map_err(e)?; }
    put(&d.join("manual.spec.json"), &v).map(|_| ())
}

/// 지금 거래 중인 무기한이 이보다 적게 오면 덜 받은 것으로 본다(12-26 = 600개 안팎) — 빠진 종목은 '상장 안 됨'이 되어 말없이 진입을 멈춘다.
const LISTED_MIN: usize = 100;
/// 바이낸스 USDT 무기한 전부의 주문 규칙: 심볼 → {digits 수량 자릿수, min_cost 최소 주문 금액, trading}.
fn binance(get: Fetch) -> Res<Map<String, Value>> {
    let v = get("https://fapi.binance.com/fapi/v1/exchangeInfo")?;
    let m = listed("Binance", &v, v["symbols"].as_array().into_iter().flatten().filter(|s| s["contractType"] == "PERPETUAL" && s["quoteAsset"] == "USDT").map(|s| {
        let min = match s["filters"].as_array().into_iter().flatten().find(|f| f["filterType"] == "MIN_NOTIONAL" || f["filterType"] == "NOTIONAL") { Some(f) => num(f.get("notional").unwrap_or(&f["minNotional"])).filter(|x| *x >= 0.0)?, None => return None };
        Some((s["symbol"].as_str()?.into(), json!({"digits": s["quantityPrecision"].as_i64().filter(|d| (0..=12).contains(d))?, "min_cost": min, "trading": s["status"] == "TRADING"})))
    }))?;
    let n = m.values().filter(|r| r["trading"] == true).count();
    if n < LISTED_MIN { Err(format!("Binance's perpetual list has only {n} — counted as unreadable")) } else { Ok(m) }
}
/// OKX USDT 무기한: 심볼 → {step 수량 단위, min_base 최소 수량(코인), min_cost}. 거래소는 둘 다 계약 수로 준다 → 계약 크기를 곱해 코인으로(12-27 사용자 결정 3 — 그 전에는 단위만 안 곱해 ETH 가 열 배 굵었다).
/// 수가 비었거나 0 이하인 줄(상장 전)은 뺀다 — 쓰는 종목이 빠지면 그 엔진의 명세가 '종목 정보에 없음'으로 멈춘다.
fn okx(get: Fetch) -> Res<Map<String, Value>> {
    let v = get("https://www.okx.com/api/v5/public/instruments?instType=SWAP")?;
    if v["code"] != "0" { return Err(format!("OKX symbol list: the exchange answered with an error (code {} {})", v["code"], v["msg"])) }      // a rejection too comes as HTTP 200 with an empty list
    let pos = |x: &Value| num(x).filter(|x| *x > 0.0);
    listed("OKX", &v, v["data"].as_array().into_iter().flatten().filter_map(|s| s["instId"].as_str()?.strip_suffix("-USDT-SWAP").map(|c| (c, s))).map(|(c, s)| {
        let one = pos(&s["ctVal"])?;
        Some((format!("{c}USDT"), json!({"step": pos(&s["lotSz"])? * one, "min_cost": 0.0, "min_base": pos(&s["minSz"])? * one})))
    }).filter(Option::is_some))
}
/// 빈 목록·모양이 다른 줄이면 오류 — 넘어가면 그 종목이 '상장 안 됨'이 되어 조용히 진입을 멈춘다.
fn listed(at: &str, v: &Value, rows: impl Iterator<Item = Option<(String, Value)>>) -> Res<Map<String, Value>> {
    let m = rows.collect::<Option<Map<_, _>>>().ok_or_else(|| format!("{at} the symbol list has another shape"))?;
    if m.is_empty() { Err(format!("{at} the symbol list is empty{}", if v["code"].is_null() { String::new() } else { format!(" (code {} {})", v["code"], v["msg"]) })) } else { Ok(m) }
}
