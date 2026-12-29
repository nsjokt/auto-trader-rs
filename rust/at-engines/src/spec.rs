//! 엔진 실행 명세를 config.yaml 에서 바로 만든다(M102.1 ②) — 켜진 전략·비중·지갑 몫·상수·종목. 재생(inputs.rs)과 운영(boot.rs)이 같은 함수를 지난다.
//! 안 옮긴 설정은 조용히 넘기지 않고 거부한다. 재생과 운영에서 다른 칸은 Place 하나가 정한다.
use at_runtime::replay::{iso_naive, parse_iso, Res};
use at_runtime::store::tf_ms;
use crate::registry::{strategies, Strategy};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::Path;

pub(crate) const DAY_US: i64 = 86_400_000_000;
/// 상장 안 된 종목의 최소 주문 금액 = 어떤 금액도 진입 못 하게.
pub(crate) const NOT_LISTED: f64 = 1e18;
/// paper 현물 수수료(현물 지갑이 있는 엔진). 선물만 쓰는 엔진은 0 으로 적는다.
/// 봉 마감 뒤 판단까지의 초 — 설정 bar_close_delay_sec 의 기본값.
pub const CLOSE_DELAY: f64 = 8.0;
pub(crate) const SPOT_FEE: f64 = 0.001;
/// 수수료·슬리피지 몫을 투입 비율에서 미리 뺀다 — 자본 전액을 주문하면 마지막 진입이 모자란다.
const FEE_BUFFER: f64 = 0.02;

/// 전략 선언: 설정 절 이름 = 비중 키 = 지갑 몫 이름. 엔진 순서 = 등록표(registry.rs) 순서. legs = (역할, 거래소, 시장).
#[derive(Clone, Copy)]
pub struct Decl { pub id: &'static str, pub label: &'static str, pub legs: &'static [(&'static str, &'static str, &'static str)] }
pub(crate) const SPOT: &[(&str, &str, &str)] = &[("main", "binance", "spot")];
#[cfg(private)]      // only the private strategies use it (M107.2)
pub(crate) const PERP: &[(&str, &str, &str)] = &[("main", "binance", "perp")];
impl Decl {
    pub fn aux(&self) -> bool { self.legs[0].2 == "equity" }
    /// Two markets held against each other (the price gap is the trade) — not compared with holding one coin.
    pub fn hedge(&self) -> bool { self.legs.len() > 1 }
}

/// 명세가 도는 곳에 따라 다른 것.
pub enum Place {
    /// Past replay: the FX rate at the start (first KRW balance of a two-market engine) · listing events. No lot or minimum-amount limits; the book is synthetic.
    Replay { fx: f64, events: Vec<(String, String)> },
    /// Paper trading: the venue's order rules. A two-market engine's wallets are written as 0 (the ledger's slots are the truth) — a balance would change the spec on every start.
    Live(Rules),
}
/// 바이낸스 = 심볼 → {digits, min_cost, trading}, OKX = 심볼 → {step, min_cost, min_base}. 못 받은 거래소는 그 거래소를 쓰는 엔진만 멈춘다.
pub struct Rules { pub binance: Res<Map<String, Value>>, pub okx: Res<Map<String, Value>> }

/// 설정 절 하나. 없는 값은 기본값, 모양이 다르면 어느 칸인지 말하고 멈춘다.
#[derive(Clone)]
pub struct Sec { pub(crate) at: String, pub(crate) m: Map<String, Value> }
impl Sec {
    pub(crate) fn of(at: &str, v: &Value) -> Res<Self> {
        match v { Value::Object(m) => Ok(Sec { at: at.into(), m: m.clone() }), Value::Null => Ok(Sec { at: at.into(), m: Map::new() }), _ => Err(format!("{at}: 표가 아님")) }
    }
    pub(crate) fn bad(&self, k: &str, want: &str) -> String { format!("설정 {}.{k}: {want} ({})", self.at, self.m.get(k).unwrap_or(&Value::Null)) }
    pub(crate) fn get<T>(&self, k: &str, d: Option<T>, want: &str, f: impl Fn(&Value) -> Option<T>) -> Res<T> {
        match self.m.get(k) { Some(v) => f(v), None => d }.ok_or_else(|| self.bad(k, want))
    }
    /// 수 — 적힌 모양(정수·소수) 그대로. d = null 이면 필수.
    pub(crate) fn n(&self, k: &str, d: Value) -> Res<Value> { self.get(k, d.is_number().then_some(d), "수여야 한다", |v| v.is_number().then(|| v.clone())) }
    pub(crate) fn f(&self, k: &str, d: f64) -> Res<f64> { self.get(k, Some(d), "수여야 한다", Value::as_f64) }
    pub(crate) fn i(&self, k: &str, d: i64) -> Res<i64> { self.get(k, Some(d), "정수여야 한다", Value::as_i64) }
    pub(crate) fn count(&self, k: &str, d: Option<u64>) -> Res<u64> { self.get(k, d, "0 이상의 정수여야 한다", Value::as_u64) }
    /// 없어도 되는 칸(없으면 null). 모양이 다르면 거부 — 받는 쪽은 못 읽은 값을 '없음'으로 보고 그 안전장치를 끈다.
    #[cfg(private)]      // only the private strategies use it (M107.2)
    pub(crate) fn opt(&self, k: &str, want: &str, ok: impl Fn(&Value) -> bool) -> Res<Value> { self.get(k, Some(Value::Null), want, |v| (v.is_null() || ok(v)).then(|| v.clone())) }
    pub(crate) fn b(&self, k: &str, d: bool) -> Res<bool> { self.get(k, Some(d), "true 또는 false 여야 한다", Value::as_bool) }
    pub(crate) fn s(&self, k: &str, d: &str) -> Res<String> { self.get(k, (!d.is_empty()).then(|| d.into()), "글자여야 한다", |v| v.as_str().filter(|s| !s.is_empty()).map(String::from)) }
    pub(crate) fn list(&self, k: &str, d: &[&str]) -> Res<Vec<String>> {
        self.get(k, (!d.is_empty()).then(|| d.iter().map(|x| x.to_string()).collect()), "비어 있지 않은 이름 목록이어야 한다",
                 |v| v.as_array().filter(|a| !a.is_empty())?.iter().map(|x| x.as_str().map(String::from)).collect())
    }
    pub(crate) fn sec(&self, k: &str) -> Res<Sec> { Sec::of(&format!("{}.{k}", self.at), self.m.get(k).unwrap_or(&Value::Null)) }
    /// 이 값일 때만 옮겼다(없으면 그 값으로 본다).
    pub(crate) fn only(&self, wants: &[(&str, Value)]) -> Res<()> {
        for (k, want) in wants {
            let Some(v) = self.m.get(*k) else { continue };
            if !(v == want || (v.is_number() && v.as_f64() == want.as_f64())) { return Err(self.bad(k, &format!("Rust 로 옮긴 값은 {want} 뿐"))) }
        }
        Ok(())
    }
}

/// 배치 하나 = 켜진 엔진 하나.
pub struct Plan { pub decl: &'static Decl, pub st: &'static Strategy, pub name: String, pub exchange: String, pub coin: String, pub interval: String, pub weight: f64, pub sec: Sec }
impl Plan {
    /// 미국 주식의 지갑 파일(설정에 적힌 data/… 경로).
    pub fn state_path(&self) -> Res<String> {
        let p = self.sec.s("state_path", "")?;
        if !(p.starts_with("data/equity_paper/") && p.ends_with(".json")) { return Err(self.sec.bad("state_path", "data/equity_paper/….json 을 꼭 적는다(전략마다 다른 파일) — 원장 백업이 그 폴더만 담는다")) }
        Ok(p)
    }
}

pub(crate) fn truthy(v: &Value) -> bool { match v { Value::Null => false, Value::Bool(b) => *b, Value::Array(a) => !a.is_empty(), Value::Object(m) => !m.is_empty(), _ => true } }

/// 켜진 엔진 전부(선언 순서). 설정 수준의 잘못은 여기서 멈춘다 — 하나도 쓰지 않는다.
pub fn plans(cfg: &Value) -> Res<Vec<Plan>> {
    let (a, b) = (cfg["account"]["initial_capital_usd"].as_f64(), cfg["risk"]["initial_capital_usd"].as_f64());
    if a.is_none() || a != b { return Err(format!("자본 설정 불일치: account {a:?} · risk {b:?} — config.yaml 의 두 initial_capital_usd 를 맞춘다")) }
    if let Some(k) = ["accounts", "deployments"].iter().find(|k| truthy(&cfg[**k])) { return Err(format!("설정 {k}: Rust 로 옮기지 않은 기능 — 비워 둔다")) }
    if let Some(k) = ["capital_glide", "reflection", "madist", "stable_kimp", "wyckoff", "ema_distance", "bos", "funding", "divergence"].iter().find(|k| truthy(&cfg[**k]["enabled"])) {
        return Err(format!("설정 {k}.enabled: Rust 로 옮기지 않은 기능 — 끈다"))
    }
    if cfg["isolation"]["enabled"] != true { return Err("설정 isolation.enabled: true 여야 한다 — 지갑 구획 없이는 전 엔진이 계좌 전체로 주문한다".into()) }
    // A strategy section this build has no registration for (the private part left out — M107.2 —, or a misspelt name) stops: skipping it would silently stop its engine
    let sections = cfg.as_object().into_iter().chain(cfg["equity"].as_object()).flatten();
    if let Some((k, _)) = sections.filter(|(_, v)| v.get("runtime").is_some()).find(|(k, _)| !strategies().iter().any(|s| s.decl.id == k.as_str())) {
        return Err(format!("설정 {k}: 이 빌드에 없는 전략 — 비공개 부분 없이 지은 것이면 그 절(config/private.yaml)을 빼거나 비공개 부분과 함께 짓는다"))
    }
    let sw = Sec::of("strategy_weights", &cfg["strategy_weights"])?;
    if let Some(k) = sw.m.iter().find(|(_, v)| !v.as_f64().is_some_and(|x| (0.0..=1.0).contains(&x))).map(|x| x.0) { return Err(sw.bad(k, "0 이상 1 이하여야 한다")) }
    let mut out: Vec<Plan> = vec![];
    for st in strategies() {
        let d = &st.decl;
        let own = if d.aux() { &cfg["equity"][d.id] } else { &cfg[d.id] };
        let mut s = Sec::of(d.id, own)?;
        if !s.b("enabled", false)? { continue }
        if let Some(b) = st.base { let mut m = Sec::of(b, &cfg[b])?.m; for k in ["drain_only", "start_date", "end_date"] { m.remove(k); } m.append(&mut s.m); s.m = m }      // the base strategy's judgement settings underneath, its own section on top; operating switches (drain only, period) stay per engine
        if s.s("runtime", "rust")? != "rust" { return Err(s.bad("runtime", "rust 뿐이다(파이썬 매매는 12-26 에 지웠다) — 쉬게 하려면 enabled: false, 청산만 하려면 drain_only: true")) }
        let mut add = |exchange: &str, coin: &str, interval: String, weight: f64, suffix: &str, sec: Sec| if weight > 0.0 {
            let name = format!("{}_{}_{}_{}{suffix}", d.id, exchange.replace(['+', '_'], "-"), coin.to_lowercase(), interval.to_lowercase());
            out.push(Plan { decl: d, st, name, exchange: exchange.into(), coin: coin.into(), interval, weight, sec })
        };
        match st.plans {
            Some(f) => f(d.id, &s, &sw, &mut add)?,
            None => { let name = s.s("name", &format!("{}_us", d.id))?; out.push(Plan { decl: d, st, name, exchange: String::new(), coin: String::new(), interval: "1d".into(), weight: 0.0, sec: s }) }
        }
    }
    let mut seen = BTreeSet::new();
    if let Some(p) = out.iter().find(|p| !seen.insert(&p.name)) { return Err(format!("엔진 이름 중복 {} — 원장·지갑 칸이 섞인다", p.name)) }
    Ok(out)
}

/// Weight of a strategy that is switched on. Missing (a misspelt key too) stops — a default of 1 is the whole account, 0 an engine that silently never runs.
pub(crate) fn share(sw: &Sec, k: &str) -> Res<f64> { sw.get(k, None, "켜 둔 전략의 비중(0~1)이 있어야 한다", Value::as_f64) }

pub struct World<'a> { pub cfg: &'a Value, pub data: &'a Path, pub place: &'a Place, pub now_us: i64 }

/// 지갑 몫: (투입 비율, [(지갑 이름, 자산, 시드 몫)]). 분수는 정확히 더해 1 이어야 한다.
type Sleeve = (f64, Vec<(String, String, f64)>);
fn frac(v: &Value, at: &str) -> Res<(i64, i64)> {
    let bad = || format!("설정 {at}: 정수 또는 \"2/3\" 꼴이어야 한다 ({v})");
    let (n, d) = match v {
        Value::Number(_) => (v.as_i64().ok_or_else(bad)?, 1),
        Value::String(s) => { let (n, d) = s.split_once('/').unwrap_or((s, "1")); (n.trim().parse().map_err(|_| bad())?, d.trim().parse().map_err(|_| bad())?) }
        _ => return Err(bad()),
    };
    if !(0..=10_000).contains(&n) || !(1..=10_000).contains(&d) || n > d { return Err(format!("설정 {at}: 0 이상 1 이하여야 한다 ({v})")) }
    Ok((n, d))
}

impl World<'_> {
    pub fn sleeve(&self, id: &str) -> Res<Sleeve> {
        let at = format!("isolation.sleeves.{id}");
        let v = Sec::of(&at, &self.cfg["isolation"]["sleeves"][id])?;
        let w = v.sec("wallets")?;
        if v.m.keys().ne(["deploy_frac", "wallets"]) || w.m.is_empty() { return Err(format!("설정 {at}: deploy_frac·wallets 둘만 있어야 한다")) }
        let (n, d) = frac(&v.m["deploy_frac"], &format!("{at}.deploy_frac"))?;
        if n == 0 { return Err(format!("설정 {at}.deploy_frac: 0 보다 커야 한다")) }
        let (mut out, mut sum) = (vec![], (0i64, 1i64));
        for k in w.m.keys() {
            let x = w.sec(k)?;
            if x.m.keys().ne(["asset", "seed"]) { return Err(format!("설정 {}: asset·seed 둘만 있어야 한다", x.at)) }
            let (a, b) = frac(&x.m["seed"], &format!("{}.seed", x.at))?;
            sum = (sum.0 * b + a * sum.1, sum.1 * b);
            out.push((k.clone(), x.s("asset", "")?, a as f64 / b as f64));
        }
        if sum.0 != sum.1 { return Err(format!("설정 {at}: 시드 몫의 합이 1 이어야 한다")) }
        Ok((n as f64 / d as f64, out))
    }
    pub fn seed(&self, p: &Plan) -> Res<f64> { Ok(self.cfg["isolation"]["base_capital_usd"].as_f64().filter(|x| *x > 0.0).ok_or("설정 isolation.base_capital_usd: 0 보다 큰 수여야 한다")? * p.weight) }

    pub fn spec(&self, p: &Plan) -> Res<Value> {
        (p.st.spec)(self, p).and_then(|mut v| {
            if let Some(w) = window(&p.sec)? {
                if p.decl.aux() && w != json!([null, 0.0]) { return Err("설정 start_date·end_date: 미국 주식 엔진은 전략 기간을 모른다 — 지운다(정리만 하려면 drain_only)".into()) }
                v["window"] = w;
            }
            Ok(v)
        }).map_err(|e| format!("{}: {e}", p.name))
    }

    /// 전략과 무관한 칸: 이름·봉·지갑·장부·한도·paper 체결. wallet = 이 엔진의 (지갑 이름, 지갑 칸의 앞부분).
    pub(crate) fn common(&self, p: &Plan, wallet: (&str, &str), spot_fee: f64) -> Res<Map<String, Value>> {
        let c = Sec::of("config", self.cfg)?;
        let (risk, iso) = (c.sec("risk")?, c.sec("isolation")?);
        let mut m = self.fills()?;
        if let Some(r) = p.sec.m.get("active_regimes") {
            if ["bull", "neutral", "bear"].iter().any(|x| !r.as_array().is_some_and(|r| r.contains(&json!(x)))) { return Err(p.sec.bad("active_regimes", "Rust 는 국면을 모른다 — 셋 다 적는다")) }
        }
        let (deploy, split) = self.sleeve(p.decl.id)?;
        if p.decl.legs.len() == 1 && !(split.len() == 1 && split[0].0 == wallet.0 && split[0].1 == "USDT") { return Err(format!("설정 isolation.sleeves.{}: 지갑은 {} USDT 하나여야 한다", p.decl.id, wallet.0)) }
        let seed = self.seed(p)?;
        put(&mut m, json!({
            "strategy": p.decl.id, "name": p.name, "interval": p.interval, "bar_seconds": tf_ms(&p.interval.to_lowercase())? / 1000,
            "deploy_frac": deploy * (1.0 - FEE_BUFFER), "multiplier": 1.0, "seed_usd": seed, "wallet": {"USDT": seed}, "wallet_key": format!("{}:{}", wallet.1, p.name), "since": iso.s("since", "")?,
            "initial_capital": risk.f("initial_capital_usd", 0.0)?, "spot_fee": spot_fee,
        }));
        Ok(m)
    }
    /// Order limits and paper-fill settings — the same for every engine and for manual orders.
    fn fills(&self) -> Res<Map<String, Value>> {
        let c = Sec::of("config", self.cfg)?;
        let (paper, risk) = (c.sec("paper_realism")?, c.sec("risk")?);
        paper.only(&[("enabled", json!(true)), ("futures_fidelity", json!(true))])?;
        if !paper.b("funding_accrual", false)? { return Err(paper.bad("funding_accrual", "true 여야 한다")) }
        let (l0, mut m) = (risk.sec("layer_0")?, Map::new());
        put(&mut m, json!({
            "close_delay": c.sec("tick_engine")?.f("bar_close_delay_sec", CLOSE_DELAY)?,
            "limits": {"max_orders_per_minute": l0.count("max_orders_per_minute", Some(30))?, "max_notional_per_coin_usd": l0.n("max_notional_per_coin_usd", json!(500.0))?,
                       "max_positions_per_strategy": risk.sec("layer_2")?.count("max_positions_per_strategy", None)?},
            "latency_mean_bps": paper.f("latency_mean_bps", 2.0)?, "latency_jitter_bps": paper.f("latency_jitter_bps", 1.5)?,
            "half_spread": 0.0, "depth_usd": if matches!(self.place, Place::Replay { .. }) { 1e9 } else { 0.0 },
        }));
        Ok(m)
    }
    /// Manual paper orders (the board): perpetuals of the coins in `manual.coins` + `manual.more_coins` (the private config's), $`usd` of their own.
    /// None = no `manual` section.
    pub(crate) fn manual(&self, usd: f64) -> Res<Option<Value>> {
        if self.cfg["manual"].is_null() { return Ok(None) }
        let s = Sec::of("manual", &self.cfg["manual"])?;
        let mut coins = if s.m.contains_key("more_coins") { s.list("more_coins", &[])? } else { vec![] };
        coins.extend(s.list("coins", &[])?);
        let mut m = self.fills()?;
        m["limits"]["max_positions_per_strategy"] = json!(5);
        put(&mut m, json!({"strategy": "manual", "name": "manual", "runtime": "rust", "interval": "1d", "bar_seconds": 86400, "state_dir": "manual", "seed_usd": usd, "initial_capital": usd,
                           "wallet": {"USDT": usd}, "wallet_key": "paper_futures:manual", "since": "2020-01-01T00:00:00", "spot_fee": 0.0, "insts": insts("binance", "perp", &coins)}));
        self.perps(m, &coins).map(Some)
    }

    /// 선물 지갑의 거래소 규칙: 수량 단위·최소 금액·수수료·유지증거금 구간.
    pub(crate) fn perp(&self, venue: &str, symbol: &str) -> Res<Value> {
        let path = self.data.join("maint_tiers.json");
        let tiers = read_json(&path)?[venue][symbol].take();                       // 표에 없는 종목(새 상장) = 빈 목록 → 지갑이 기본 유지증거금률로 센다
        let mut r = json!({"qty_step": 0.0, "qty_digits": null, "min_cost": 0.0, "min_base": 0.0, "fee": if venue == "okx" { 0.0005 } else { 0.0004 }, "tiers": if tiers.is_array() { tiers } else { json!([]) },
                           "tier_by_qty": venue == "okx", "liq_fee": if venue == "okx" { Value::Null } else { json!(0.0125) }});
        if let Place::Live(t) = self.place {
            if venue == "okx" {
                let x = t.okx.as_ref().map_err(Clone::clone)?.get(symbol).ok_or_else(|| format!("{symbol}: OKX 종목 정보에 없음 — 수량 단위를 모르는 채로 명세를 만들지 않는다"))?;
                for (k, from) in [("qty_step", "step"), ("min_cost", "min_cost"), ("min_base", "min_base")] { r[k] = x[from].clone() }
            } else {
                let gone = json!({"digits": 0, "min_cost": NOT_LISTED});
                let x = t.binance.as_ref().map_err(Clone::clone)?.get(symbol).unwrap_or(&gone);
                (r["qty_digits"], r["min_cost"]) = (x["digits"].clone(), x["min_cost"].clone());
            }
        }
        Ok(r)
    }

    /// perps = 코인마다의 규칙, perp = 첫 코인 것(코인이 없으면 BTC — 지갑은 거래소 공통 수수료로 만든다).
    pub(crate) fn perps(&self, mut m: Map<String, Value>, coins: &[String]) -> Res<Value> {
        let rules = coins.iter().map(|c| { let y = format!("{c}USDT"); self.perp("binance", &y).map(|r| (y, r)) }).collect::<Res<Map<_, _>>>()?;
        m.insert("perp".into(), match coins.first() { Some(c) => rules[&format!("{c}USDT")].clone(), None => self.perp("binance", "BTCUSDT")? });
        m.insert("perps".into(), rules.into());
        Ok(m.into())
    }
}

pub(crate) fn put(m: &mut Map<String, Value>, v: Value) { if let Value::Object(mut x) = v { m.append(&mut x) } }
#[cfg(private)]      // only the private strategies use it (M107.2)
pub(crate) fn bps(x: f64) -> f64 { x / 10_000.0 }
pub fn read_json(p: &Path) -> Res<Value> { serde_json::from_str(&std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?).map_err(|e| format!("{}: {e}", p.display())) }
/// 설정의 "data/…" 경로 → 자료 폴더 아래.
pub fn under(data: &Path, p: &str) -> Res<std::path::PathBuf> { p.strip_prefix("data/").map(|r| data.join(r)).ok_or_else(|| format!("설정 경로 {p}: data/ 아래여야 한다")) }

pub(crate) fn inst(venue: &str, market: &str, base: &str) -> Value {
    let (symbol, cur) = if venue == "upbit" { (format!("KRW-{base}"), "KRW") } else { (format!("{base}USDT"), "USDT") };
    json!({"id": format!("{}:{symbol}.{}", venue.to_uppercase(), market.to_uppercase()), "symbol": symbol, "venue": venue, "asset_class": "crypto", "market": market, "currency": cur, "base": base})
}
pub(crate) fn insts<'a>(venue: &str, market: &str, coins: impl IntoIterator<Item = &'a String>) -> Map<String, Value> { coins.into_iter().map(|c| (c.clone(), inst(venue, market, c))).collect() }

/// 전략 기간(UTC, 시작 포함·끝 제외) → 명세의 window [시작, 끝](초). drain_only = 새 진입 없이 청산만. 없으면 None.
fn window(s: &Sec) -> Res<Option<Value>> {
    if s.b("drain_only", false)? { return Ok(Some(json!([null, 0.0]))) }
    let at = |k: &str| -> Res<Option<f64>> {
        let bad = || s.bad(k, "2027-01-10 또는 2027-01-10T08:00 꼴이어야 한다");
        let v = match s.m.get(k) { None | Some(Value::Null) => return Ok(None), Some(v) => v.as_str().map(|x| x.strip_suffix("+00:00").unwrap_or(x)).ok_or_else(bad)? };
        if v.is_empty() { return Ok(None) }
        let full = match v.len() { 10 => format!("{v}T00:00:00"), 16 => format!("{v}:00"), _ => v.to_string() };
        let us = parse_iso(&full).map_err(|_| bad())?;
        if iso_naive(us) != full { return Err(bad()) }               // 13월·30일짜리 2월을 다른 날로 읽지 않는다
        Ok(Some(us as f64 / 1e6))
    };
    let (a, b) = (at("start_date")?, at("end_date")?);
    if a.zip(b).is_some_and(|(a, b)| b <= a) { return Err(s.bad("end_date", "start_date 보다 뒤여야 한다")) }
    Ok((a.is_some() || b.is_some()).then(|| json!([a, b])))
}

/// "YYYY-MM-DD" ↔ 1970-01-01 부터의 날 수.
pub fn days(s: &str) -> Res<i64> { parse_iso(&format!("{s}T00:00:00")).map(|us| us.div_euclid(DAY_US)) }
pub fn iso_day(d: i64) -> String { iso_naive(d * DAY_US)[..10].into() }

/// 뉴욕 증권거래소가 여는 날 — 평일이고 정규 휴장일이 아니다. 임시 휴장(국장 등)은 모른다.
#[cfg(private)]      // only the private strategies use it (M107.2)
pub(crate) fn nyse_open(d: i64) -> bool {
    let wd = |d: i64| (d + 3).rem_euclid(7);                                   // 0 = 월요일
    if wd(d) >= 5 { return false }
    let y: i64 = iso_day(d)[..4].parse().unwrap_or(0);                         // 방금 적은 날짜라 늘 읽힌다(아래 on 도)
    let on = |md: &str| days(&format!("{y:04}-{md}")).unwrap_or(i64::MIN);
    let nth = |first: &str, w: i64, n: i64| { let f = on(first); f + (w - wd(f)).rem_euclid(7) + 7 * (n - 1) };      // 그달 n번째 요일
    let near = |md: &str| { let x = on(md); match wd(x) { 5 => x - 1, 6 => x + 1, _ => x } };                        // 주말이면 가까운 평일
    let new_year = { let x = on("01-01"); if wd(x) == 6 { x + 1 } else { x } };                                       // 토요일은 옮기지 않는다(전년 12-31 은 연다)
    let easter = {
        let (a, b, c) = (y % 19, y / 100, y % 100);
        let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
        let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
        let k = h + l - 7 * ((a + 11 * h + 22 * l) / 451) + 114;
        on(&format!("{:02}-{:02}", k / 31, k % 31 + 1))
    };
    let closed = [new_year, nth("01-01", 0, 3), nth("02-01", 0, 3), easter - 2, nth("05-25", 0, 1), if y >= 2022 { near("06-19") } else { i64::MIN }, near("07-04"), nth("09-01", 0, 1), nth("11-01", 3, 4), near("12-25")];
    !closed.contains(&d)
}
