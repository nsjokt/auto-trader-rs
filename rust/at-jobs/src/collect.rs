//! 작은 수집 넷 — 분기물 베이시스 알림 · 빗썸 유의 · 앱 순위 · 시총 순위. 지나간 날은 다시 못 받는 기록이라 이어 쓰기만 한다.
//! shortcut: parquet 를 쓰는 코드가 없어 새 줄은 옆의 .jsonl 에 쓴다(옛 .parquet 은 그대로 둔다) — 자료 저장소(at-data)가 합쳐지고 읽는 연구가 생기면 한 파일로 모은다.
use crate::web::{json, num, Get};
use crate::{alerts, Res};
use at_runtime::replay::{iso_naive, iso_utc};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const DAY: i64 = 86_400_000_000;

/// 이어 쓰는 JSON 줄 파일을 열고 이미 있는 줄을 읽는다. 쓰다 끊긴 마지막 줄은 걷어 낸다. 가운데가 깨졌으면 오류.
fn open(p: &Path) -> Res<(File, Vec<Value>)> {
    let e = |x: std::io::Error| format!("{}: {x}", p.display());
    fs::create_dir_all(p.parent().unwrap()).map_err(e)?;
    let mut f = File::options().append(true).create(true).open(p).map_err(e)?;
    let old = fs::read(p).map_err(e)?;
    let keep = old.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
    let mut rows = old[..keep].split(|c| *c == b'\n').filter(|l| !l.is_empty()).map(serde_json::from_slice).collect::<Result<Vec<Value>, _>>().map_err(|x| format!("{}: {x}", p.display()))?;
    match serde_json::from_slice(&old[keep..]) {
        Ok(v) => { rows.push(v); f.write_all(b"\n").map_err(e)? }      // 다 적혔고 줄바꿈만 빠짐
        Err(_) => f.set_len(keep as u64).map_err(e)?,      // 끊긴 줄(또는 빈 끝) — 다음에 다시 적힌다
    }
    Ok((f, rows))
}
fn append(mut f: File, rows: &[Value]) -> Res<()> { f.write_all(rows.iter().map(|r| format!("{r}\n")).collect::<String>().as_bytes()).and_then(|_| f.sync_data()).map_err(|e| format!("appending: {e}")) }

/// 그 시각의 시총 순위 50(하루 한 줄, 안정·포장·거래소 코인 빼고) → data/universe/top_n_history.jsonl {"date", "rows": [[기호, 순위, 시총]]}. date = UTC 날짜(옛 파일과 같다).
pub fn top_n(dir: &Path, now_us: i64, get: Get) -> Res<String> {
    /// core/universe.py 의 STABLES·WRAPPED·EXCH_TOKENS.
    const OUT: &str = " USDT USDC DAI USDE USDS TUSD USDD FDUSD PYUSD USD1 BUSD GUSD FRAX USDP LUSD STETH WSTETH WBTC WETH WEETH RETH CBBTC WBETH SOLVBTC LEO OKB CRO BGB GT KCS HT WBT MX BTSE ";
    let (day, (f, old)) = (&iso_naive(now_us)[..10], open(&dir.join("top_n_history.jsonl"))?);
    if old.iter().any(|r| r["date"] == day) { return Ok(format!("{day} is already there")) }
    let v = json(get, "https://api.coinpaprika.com/v1/tickers")?;
    let mut all: Vec<(i64, String, Option<f64>)> = v.as_array().ok_or("odd shape of the market cap ranking")?.iter().map(|x| Some((x["rank"].as_i64()?, x["symbol"].as_str()?.to_uppercase(), num(&x["quotes"]["USD"]["market_cap"])))).collect::<Option<_>>().ok_or("a row has no rank or symbol")?;
    all.retain(|x| x.0 > 0);      // 0 = 죽은 코인
    all.sort_by_key(|x| x.0);
    let rows: Vec<Value> = all.iter().filter(|x| !OUT.contains(&format!(" {} ", x.1))).take(50).enumerate().map(|(i, x)| json!([x.1, i + 1, x.2])).collect();
    if rows.len() < 50 { return Err(format!("only {} in the market cap ranking — not written", rows.len())) }
    append(f, &[json!({"date": day, "rows": rows})])?;
    Ok(format!("{day} market cap ranking {} · {} days so far", rows.len(), old.len() + 1))
}

/// 빗썸 공지 + 거래유의 상태가 바뀐 종목 → data/announcements/bithumb_notices.jsonl · bithumb_warning_log.jsonl. 공식 공개 API 만(웹 공지 화면은 봇 차단). 공지는 최근 5건만 주므로 매시간 돈다.
pub fn bithumb(dir: &Path, now_us: i64, get: Get) -> Res<String> {
    let at = iso_naive(now_us);
    let notices = || -> Res<usize> {
        let v = json(get, "https://feed-api.bithumb.com/v1/notices?count=20")?;
        let (f, old) = open(&dir.join("bithumb_notices.jsonl"))?;
        let mut seen: HashSet<String> = old.iter().filter_map(|r| r["url"].as_str().map(String::from)).collect();
        let mut new = vec![];
        for x in v.as_array().filter(|a| !a.is_empty()).ok_or("odd shape of the notices")? {
            let url = x["pc_url"].as_str().ok_or("a notice has no address")?;
            if !x["title"].is_string() || !x["published_at"].is_string() { return Err(format!("a notice has no title or time {url}")) }
            if seen.insert(url.into()) { new.push(json!({"title": x["title"], "categories": x["categories"], "url": url, "published_at_kst": x["published_at"], "fetched_at": at})) }
        }
        append(f, &new).map(|_| new.len())
    };
    let warnings = || -> Res<usize> {
        let v = json(get, "https://api.bithumb.com/v1/market/all?isDetails=true")?;
        let (f, old) = open(&dir.join("bithumb_warning_log.jsonl"))?;
        let last: HashMap<&str, &str> = old.iter().filter_map(|r| Some((r["market"].as_str()?, r["market_warning"].as_str()?))).collect();
        let mut new = vec![];
        for x in v.as_array().filter(|a| !a.is_empty()).ok_or("odd shape of the symbol list")? {
            let (m, w) = (x["market"].as_str().ok_or("no symbol name")?, x["market_warning"].as_str().ok_or_else(|| format!("no warning state {}", x["market"]))?);      // a missing one is not written as 'lifted'
            if last.get(m) != Some(&w) { new.push(json!({"market": m, "market_warning": w, "seen_at": at})) }
        }
        append(f, &new).map(|_| new.len())
    };
    match (notices(), warnings()) {      // 한쪽을 못 받아도 다른 쪽은 적는다
        (Ok(a), Ok(b)) => Ok(format!("notices +{a} · changes of the warning state {b}")),
        (a, b) => Err([a.err(), b.err()].into_iter().flatten().collect::<Vec<_>>().join(" / ")),
    }
}

/// 늘 100개가 온다(12-22~26 운영 기록). 반도 안 되면 짧은 답이다.
const RANKS: usize = 50;
/// 애플 앱스토어 무료 앱 순위(한국·미국 × 금융·전체) → data/app_rank/YYYYMMDD.json.gz. 못 받은 순위는 null 로 적고 오류로 끝난다.
pub fn app_ranks(dir: &Path, now_us: i64, get: Get) -> Res<String> {
    let day = iso_naive(now_us)[..10].replace('-', "");
    let p = dir.join(format!("{day}.json.gz"));
    if p.exists() { return Ok(format!("{day} is already there")) }
    let (mut feeds, mut bad) = (json!({}), vec![]);
    for c in ["kr", "us"] {
        for g in ["6015", ""] {
            let k = format!("{c}_{}", if g.is_empty() { "all" } else { g });
            let got = json(get, &format!("https://itunes.apple.com/{c}/rss/topfreeapplications/limit=200{}/json", if g.is_empty() { String::new() } else { format!("/genre={g}") })).and_then(|v|
                v["feed"]["entry"].as_array().and_then(|a| a.iter().enumerate().map(|(i, x)| Some(json!({"rank": i + 1, "id": x["id"]["attributes"]["im:id"].as_str()?, "name": x["im:name"]["label"].as_str()?}))).collect::<Option<Vec<_>>>()).filter(|a| a.len() >= RANKS).ok_or_else(|| "odd shape or a short answer".into()));
            match got { Ok(a) => feeds[&k] = a.into(), Err(e) => { feeds[&k] = Value::Null; bad.push(format!("{k}: {e}")) } }
        }
    }
    if bad.len() == 4 { return Err(bad.join(" / ")) }
    let e = |x: std::io::Error| format!("{}: {x}", p.display());
    fs::create_dir_all(dir).map_err(e)?;
    let tmp = p.with_extension("tmp");
    let mut z = Command::new("gzip").arg("-c").stdin(Stdio::piped()).stdout(File::create(&tmp).map_err(e)?).spawn().map_err(|x| format!("gzip: {x}"))?;
    z.stdin.take().unwrap().write_all(json!({"collected_at_utc": iso_utc(now_us), "feeds": feeds}).to_string().as_bytes()).map_err(e)?;
    if !z.wait().map_err(e)?.success() {
        let _ = fs::remove_file(&tmp);      // 치우기까지 안 되어도 알릴 것은 gzip 실패다
        return Err("gzip failed".into())
    }
    fs::rename(&tmp, &p).map_err(e)?;
    if bad.is_empty() { Ok(format!("{day} four app rankings saved")) } else { Err(format!("{day} saved, rankings missing — {}", bad.join(" / "))) }
}

/// 비트코인·이더리움 분기물이 현물보다 연 10% 넘게 비싸면 한 번 알린다(#516 cash-and-carry 재방문 조건). 7.5% 아래로 내려가면 다시 켜진다.
/// 잔존 30~190일만 — 만기가 가까우면 작은 차이도 연으로 늘려 커 보인다(잔존 8일·차이 0.3% 가 연 14% 로 울린 적 있음).
pub fn basis(state: &Path, outbox: &Path, now_us: i64, get: Get) -> Res<String> {
    const ON: f64 = 0.10;
    const REARM: f64 = 0.075;
    let mut st: Value = match fs::read(state) {
        Ok(b) => serde_json::from_slice(&b).ok().filter(Value::is_object).ok_or_else(|| format!("{}: broken", state.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(format!("{}: {e}", state.display())),
    };
    let okx = |path: &str| json(get, &format!("https://www.okx.com/api/v5/{path}")).and_then(|v| v["data"].as_array().filter(|a| v["code"] == "0" && !a.is_empty()).cloned().ok_or_else(|| format!("OKX {path} odd shape")));
    let last = |v: &Value| num(&v["last"]).filter(|x| *x > 0.0);
    let (futs, prices, mut spot) = (okx("public/instruments?instType=FUTURES")?, okx("market/tickers?instType=FUTURES")?, HashMap::new());
    for c in ["BTC", "ETH"] { spot.insert(c, last(&okx(&format!("market/ticker?instId={c}-USDT"))?[0]).ok_or("odd OKX spot price")?); }
    let (mut said, mut blind, mut fired) = (vec![], vec![], 0);
    for f in &futs {
        let id = f["instId"].as_str().unwrap_or("");
        let p: Vec<&str> = id.split('-').collect();      // BTC-USD-261225 만 — 변종(_UM 등)은 뺀다
        let [c, "USD" | "USDT", d] = p[..] else { continue };
        let (Some(s), true) = (spot.get(c), d.len() == 6 && d.bytes().all(|b| b.is_ascii_digit())) else { continue };
        let days = (num(&f["expTime"]).ok_or_else(|| format!("{id}: no expiry"))? * 1000.0 - now_us as f64) / DAY as f64;
        if !(30.0..=190.0).contains(&days) { continue }
        let Some(px) = prices.iter().find(|t| t["instId"] == id).and_then(last) else { blind.push(id); continue };
        let gap = px / s - 1.0;
        let ann = gap * 365.0 / days;
        said.push(format!("{id} {days:.0} days {:+.2}% a year", ann * 100.0));
        if ann >= ON && st[id]["last_level"] != "action" {
            // the alert first — if it died after writing the state, that alert would never go out
            alerts::put(outbox, now_us as f64 / 1e6, "basis_watch", "warning", &format!("🚨 Quarterly basis reached the line for action: {id} {:+.1}% a year ({days:.0}d left, basis {:+.2}%) — see the cash-and-carry playbook (docs/quarterly_basis_playbook). Switching it on = the user decides.", ann * 100.0, gap * 100.0))?;
            st[id] = json!({"armed": false, "last_level": "action"});
            fired += 1;
        } else if ann < REARM { st[id] = json!({"armed": true, "last_level": ""}) }
    }
    if said.is_empty() { return Err(format!("no quarterly contract to measure (no price: {})", blind.join(", "))) }
    crate::replace(state, &st.to_string())?;      // 울리지 않아도 적는다 — 이 파일의 시각이 마지막으로 돈 때다(core/health_probes.py)
    Ok(format!("alerts {fired} · {}{}", said.join(" · "), if blind.is_empty() { String::new() } else { format!(" · no price: {}", blind.join(", ")) }))
}
