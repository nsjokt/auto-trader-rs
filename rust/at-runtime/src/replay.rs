//! 리플레이 드라이버 — Python backtest/replay/driver.ReplayDriver.run(봉 마감 이벤트·1분 감시 계층)과 같은 순서.
//! 엔진은 Engine 트레이트로 꽂는다. 틱 판단은 없다: 1분 감시(minute_guard)를 켠 fixed_tick 엔진은 Python 에서도 틱 판정이 꺼진다
//! (guard_external). 그래서 이벤트 = 봉 마감 시각만, 1분 감시는 매 봉 마감 직전과 끝에 그 사이 끝난 1분봉을 시각순으로 본다
//! (Python 은 경로 이벤트마다 조금씩 보지만 청산은 분 끝 시각순이라 같은 결과 — 거래 골든이 증명).
use crate::clock::{bar_index, SimClock};
use crate::data::Minutes;
use crate::market::{synthetic_book, HistMarket};
use crate::ledger::Ledger;
use crate::limits::Limits;
use crate::perp::PerpWallet;
use crate::quotes::Quotes;
use crate::risk::{Decision, RestoredOpen, Risk};
use crate::store::{Bar, BarStore};
use crate::wallet::SpotWallet;
use at_core::fill::Level;
use at_core::guard::{evaluate_minute, Bar as GBar, Pos, Reason};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub type Res<T> = Result<T, String>;

/// 마지막 정산 뒤 이만큼 지나 물으면 펀딩 자료가 끝난 것(정산 주기 최대 8시간).
const FUNDING_GAP_MS: i64 = 9 * 3_600_000;

/// 엔진이 쓰는 실행 환경(리플레이 = 가상 시계·과거 시세·paper 지갑).
pub struct Ctx {
    pub clock: SimClock,
    pub market: HistMarket,
    pub stores: HashMap<(String, String), BarStore>,   // (종목 id, 봉 주기)
    pub minutes: HashMap<String, Minutes>,             // 심볼 → 1분봉
    pub wallet: SpotWallet,
    pub perps: HashMap<String, (PerpWallet, String)>,  // 엔진 → (선물 지갑, paper_state 키). 여기 있는 엔진은 현물 지갑을 안 쓴다
    pub risk: Risk,
    pub half_spread: f64,
    pub depth_usd: f64,
    pub trades: Vec<Value>,                            // 원장 거래 행(Python trades 표와 같은 열)
    pub ledger: Option<(Ledger, String)>,              // (원장, 이 엔진 지갑의 paper_state 키). None = 메모리만(골든)
    pub live: Option<Live>,                            // 상시 실행(live.rs)만
    pub funding: HashMap<String, Vec<(i64, f64)>>,     // 심볼 → 과거 펀딩(리플레이만, 라이브 = 시세 서비스)
    pub funding_gaps: std::cell::RefCell<std::collections::BTreeMap<String, (i64, i64)>>,      // 재생: "거래소:심볼" → (펀딩 자료 끝, 그 뒤를 물은 가장 늦은 시각) ms. 그 뒤 펀딩은 0 으로 계산되므로 부른 쪽이 멈출지 정한다
    pub broken: Option<String>,                        // 체결을 원장에 못 남김 → 루프가 끝내고 다시 시작
    pub minute_files: HashMap<String, Vec<PathBuf>>,   // 심볼 → 1분봉 파일(재생에서 보유할 때만 읽는다 — 수십 종목이면 수 GB)
    pub spots: HashMap<String, (SpotWallet, String)>,  // 엔진 → (현물 지갑, 지갑 칸) — 한 재생에 현물 엔진이 여럿일 때 · the Binance spot of an engine holding several wallets
    pub krws: HashMap<String, (SpotWallet, String)>,   // engine → (KRW spot wallet, wallet slot) — a two-market engine's Upbit side
    pub also: HashMap<String, String>,                 // engine → name of the adjustment rows counted in its book (rebalancing)
    pub fx: Option<FxTable>,                           // 과거 환율(재생만, 라이브 = 시세 서비스)
    pub notes: Vec<(f64, String)>,                     // 사람에게 알릴 말(시각, 글) 최근 10개 — 상태 파일로 나가 봇이 메신저로 보낸다(core/rust_seat)
    pub waits: Vec<crate::orders::Wait>,               // 결과를 모르는 주문(orders.rs)
    pub unsold: Vec<String>,                           // 하려다 안 된 청산(포지션 id) — 라이브는 다음 틱에 다시, 60초째면 봇에 넘긴다(live.rs)
    pub venue: Option<crate::orders::Venue>,           // 시험이 넣는 거래소 대답. None = 늘 바로 체결(paper)
    pub why: std::cell::RefCell<Vec<Value>>,           // 이번 판단에서 엔진이 비교한 값(saw) — 상태 파일로 나가 화면이 읽는다. 판단에는 안 쓴다
    pub entry_block: Option<String>,                   // 있으면 새 진입을 안 한다(정지 스위치·오류)
    pub arrived: Option<Vec<String>>,                  // 기한을 넘겨 이제 온 봉("id 주기") 때문에 같은 마감을 다시 판단하는 중(12-28 사용자 "봉이 늦어도 전략이 돌아야 해"). None = 그 마감의 첫 판단
    pub stale: bool,                                   // 이번에 판단하는 봉은 이 프로그램이 뜨기 전에 닫혔다(live.rs) — the signal price has passed, so bar-signal engines do not enter (12-27 user decision 1)
    pub hold: Option<String>,                          // 기동 대사가 찾은 어긋남 — 다시 시작해 맞을 때까지 새 진입만 막는다(live.rs)
}

/// 상시 실행에만 있는 것: 호가 출처(None = 과거 시세, 가상 시계 시험용) · 자라는 시세 저장소(None = 다시 안 연다) · 계좌 공유 한도.
pub struct Live { pub quotes: Option<Quotes>, pub store: Option<PathBuf>, pub limits: Arc<Mutex<Limits>>,
                  pub lease: Option<(String, String)>, pub lost: std::cell::Cell<bool> }      // (엔진, 소유자) — 주문 직전 확인용 · 자리를 잃음

/// 엔진이 읽는 봉 시리즈.
#[derive(Clone, Debug)]
pub struct Series { pub id: String, pub venue: String, pub market: String, pub base: String, pub tf: String }

impl Ctx {
    /// 지갑·위험만 있는 빈 환경(시세·원장·라이브 없음) — 조립하는 쪽이 필요한 것만 채운다.
    pub fn bare(wallet: SpotWallet, risk: Risk) -> Self {
        Ctx { clock: SimClock::new(0.0), market: HistMarket::new(), stores: HashMap::new(), minutes: HashMap::new(), wallet, perps: HashMap::new(), risk, half_spread: 0.0, depth_usd: 0.0,
              trades: vec![], ledger: None, live: None, funding: HashMap::new(), funding_gaps: Default::default(), arrived: None, broken: None, notes: vec![], waits: vec![], unsold: vec![], venue: None, why: Default::default(), entry_block: None, stale: false, hold: None, spots: HashMap::new(), krws: HashMap::new(), also: HashMap::new(), fx: None, minute_files: HashMap::new() }
    }
    /// 방금 비교한 조건 하나(라이브만): 무엇의(who) 어떤 조건(what)이 지금 값 v, 기준 line. side = 1 사는 쪽 충족 · -1 파는 쪽 충족 · 2 둘 다 · 0 미충족. 같은 조건을 다시 보면 새 값으로.
    pub fn saw(&self, who: &str, what: &str, v: f64, line: f64, side: i8) {
        if self.live.is_none() { return }
        let mut w = self.why.borrow_mut();
        w.retain(|x| x["who"] != who || x["what"] != what);
        w.push(serde_json::json!({"who": who, "what": what, "v": v, "line": line, "side": side}));
    }
    /// 사람이 알아야 할 일. fault 와 달리 매매를 막지 않는다.
    pub fn tell(&mut self, msg: String) {
        eprintln!("alert: {msg}");
        if self.notes.len() >= 10 { self.notes.remove(0); }
        self.notes.push((self.clock.time(), msg));
    }
    /// 이 엔진의 현물 지갑: 따로 등록됐으면 그것, 아니면 ctx 의 것(엔진 하나).
    pub fn spot(&mut self, engine: &str) -> &mut SpotWallet { match self.spots.get_mut(engine) { Some(w) => &mut w.0, None => &mut self.wallet } }
    pub fn perp(&mut self, engine: &str) -> Res<&mut PerpWallet> { self.perps.get_mut(engine).map(|w| &mut w.0).ok_or_else(|| format!("{engine}: no futures wallet")) }
    /// 진입 등록: 메모리(한도 집계) + 원장.
    pub fn register_open(&mut self, pid: &str, engine: &str, symbol: &str, size: f64, sector: &str, state: &Value) -> Res<()> {
        self.register_open_as("directional", pid, engine, symbol, size, sector, state, &[])
    }
    /// slots = 같이 바뀌는 전략 상태 칸(한 트랜잭션).
    #[allow(clippy::too_many_arguments)]
    pub fn register_open_as(&mut self, trade_type: &str, pid: &str, engine: &str, symbol: &str, size: f64, sector: &str, state: &Value, slots: &[(&str, Value)]) -> Res<()> {
        self.usable()?;
        self.risk.register_open(pid, engine, symbol, size);
        let r = match &self.ledger { Some((l, _)) => l.register_open(pid, engine, symbol, trade_type, size, &iso_naive(self.clock.us()), sector, state, self.wallets(engine), slots), None => Ok(()) };
        self.written(r)
    }
    /// 이 엔진이 쥔 지갑 전부(칸 이름, 지금 상태) — 따로 등록된 것이 없으면 ctx 의 현물 지갑.
    fn wallets(&self, engine: &str) -> Vec<(&str, Value)> {
        let mut v: Vec<(&str, Value)> = [&self.krws, &self.spots].iter().filter_map(|m| m.get(engine)).map(|(w, k)| (k.as_str(), w.to_json())).collect();
        if let Some((w, k)) = self.perps.get(engine) { v.push((k, w.to_json())) }
        if v.is_empty() { v.push((self.ledger.as_ref().map_or("", |l| &l.1), self.wallet.to_json())) }
        v
    }
    /// 거래 없이 지갑·전략 상태·포지션 상태만 한 번에 저장(지갑 사이 이체, 한 다리만 된 청산). 실패 = 원장에서 다시 시작.
    pub fn save_all(&mut self, engine: &str, slots: &[(&str, Value)], pos: Option<(&str, &Value)>) -> Res<()> {
        self.usable()?;
        let r = match &self.ledger { Some((l, _)) => l.save_all(self.wallets(engine), slots, pos), None => Ok(()) };
        self.written(r)
    }
    /// 원장 쓰기가 실패하면 메모리만 앞서 있다 → 더 쓰지 않고 끝내 원장에서 다시 시작한다(쓰기 실패 = 되돌림이라 파일은 둘 다 실패 전 그대로).
    pub(crate) fn usable(&self) -> Res<()> { self.broken.as_ref().map_or(Ok(()), |e| Err(e.clone())) }
    pub(crate) fn written(&mut self, r: Res<()>) -> Res<()> { if let Err(e) = &r { self.broken = Some(format!("{UNSAVED}: {e}")) } r }
    /// 청산 기록: 자본·장부 반영 → row 에 capital_after 를 채워 원장으로.
    pub fn record_close(&mut self, engine: &str, pid: &str, pnl: f64, row: Value) -> Res<()> { self.record_close_with(engine, pid, pnl, row, &[]) }
    /// 청산 기록 + 같이 바뀌는 전략 상태 칸을 한 번에.
    pub fn record_close_with(&mut self, engine: &str, pid: &str, pnl: f64, mut row: Value, slots: &[(&str, Value)]) -> Res<()> {
        self.settle()?;
        row["capital_after"] = self.risk.record_close(pid, pnl).ok_or("a position that is not in the ledger")?.into();
        self.write_row(engine, pid, row, slots)
    }
    /// 포지션 없는 운영 손익(재조정) + 같이 바뀌는 지갑·전략 칸을 한 번에.
    #[allow(clippy::too_many_arguments)]
    pub fn record_adjustment(&mut self, engine: &str, label: &str, coin: &str, pnl: f64, size: f64, meta: Value, slots: &[(&str, Value)]) -> Res<()> {
        self.settle()?;
        let (at, cap) = (iso_naive(self.clock.us()), self.risk.adjust(engine, pnl, self.also.get(engine).is_some_and(|a| a == label)));
        self.write_row(engine, "", serde_json::json!({"engine": label, "symbol": coin, "trade_type": "adjustment", "size_usd": size, "pnl_usd": pnl, "capital_after": cap, "opened_at": at, "closed_at": at,
                                                      "quantity": null, "instrument_id": null, "asset_class": null, "venue": null, "currency": null, "metadata": meta}), slots)
    }
    /// 기록 전: 앞선 저장 실패가 없고, 전체 자본에 다른 프로세스 엔진의 손익까지 들어 있다.
    fn settle(&mut self) -> Res<()> {
        self.usable()?;
        if let (Some(_), Some((l, _))) = (&self.live, &self.ledger) {                                            // 다른 프로세스 엔진의 손익까지
            let t = l.total_pnl();
            if let Err(e) = &t { self.written(Err(e.clone()))? }
            self.risk.sync_total(t?);
        }
        Ok(())
    }
    fn write_row(&mut self, engine: &str, pid: &str, row: Value, slots: &[(&str, Value)]) -> Res<()> {
        let r = match &self.ledger { Some((l, _)) => l.record_close(pid, &row, self.wallets(engine), slots), None => Ok(()) };
        self.written(r)?;
        self.trades.push(row);
        Ok(())
    }
    /// 재시작 복원: 자본·장부·열린 포지션·지갑. 엔진 자신의 포지션은 돌려준다(Engine::restore 로).
    pub fn restore(&mut self, engine: &str, since: &str) -> Res<Vec<RestoredOpen>> {
        let Some((l, k)) = &self.ledger else { return Ok(vec![]) };
        let lost = l.orders_reset(engine)?;
        if lost > 0 { eprintln!("{engine}: {lost} unfinished orders — not in the wallet, closed as 'not sent'") }
        let r = l.restore(engine, self.also.get(engine).map_or(engine, |a| a.as_str()), since)?;
        // 쓰던 지갑 칸이 사라졌으면 멈춘다 — 아래에서 명세 금액으로 새로 적으면 그동안의 손익·잔고가 말없이 지워지고 다음 기동부터는 흔적도 없다
        let mut keys: Vec<&str> = self.perps.get(engine).into_iter().map(|x| x.1.as_str()).chain([&self.krws, &self.spots].into_iter().filter_map(|m| m.get(engine)).map(|x| x.1.as_str())).collect();
        if keys.is_empty() { keys.push(k) }
        let gone = keys.iter().filter_map(|k| match l.state(k) { Ok(Some(_)) => None, Ok(None) => Some(Ok(*k)), Err(e) => Some(Err(e)) }).collect::<Res<Vec<_>>>()?;
        if !gone.is_empty() && (gone.len() < keys.len() || l.used(engine, since)?) { return Err(format!("{engine}: a wallet in use has vanished {gone:?} — not starting with a new one (restore it from a copy, then again)")) }
        self.risk.restore(engine, r.total_pnl, r.engine_pnl, &r.open);
        let mut any = false;
        if let Some((w, key)) = self.perps.get_mut(engine) {
            any = true;
            match l.state(key)? { Some(v) => w.load(&v)?, None => l.save_state(key, &w.to_json())? }
        }
        for m in [&mut self.krws, &mut self.spots] {
            let Some((w, key)) = m.get_mut(engine) else { continue };
            any = true;
            match l.state(key)? { Some(v) => w.load(&v).map_err(|e| format!("wallet {key}: {e}"))?, None => l.save_state(key, &w.to_json())? }
        }
        if !any { match l.state(k)? { Some(v) => self.wallet.load(&v).map_err(|e| format!("wallet {k}: {e}"))?, None => l.save_state(k, &self.wallet.to_json())? } }
        let mine: Vec<RestoredOpen> = r.open.into_iter().filter(|o| o.engine == engine).collect();
        self.hold = self.mismatch(engine, &mine);
        if let Some(w) = self.hold.clone() { self.tell(format!("{engine}: {w} — new entries blocked (exits go on), needs a check")) }
        Ok(mine)
    }
    /// 기동 대사(M88.1): 원장의 보유와 이 엔진의 선물 지갑이 어긋났나. 지갑에 없다고 장부를 지우지 않는다(보고 없음 ≠ 포지션 없음) — 판단은 사람이.
    /// shortcut: 현물 잔고(코인 수량)는 안 본다 — 수수료 잔량과 섞여 수량 규칙이 따로 필요, live(M17) 전에 추가.
    fn mismatch(&self, engine: &str, rows: &[RestoredOpen]) -> Option<String> {
        let (w, _) = self.perps.get(engine)?;
        let (mut want, mut blank) = (vec![], vec![]);
        for o in rows {
            let v: Value = o.state.as_deref().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();      // 못 읽으면 아래 '포지션 id 가 없음'으로 드러난다
            if !v["short_fill"].is_null() { continue }                                                           // 숏은 이미 닫고 현물만 남은 김프 보유
            match ["futures_position_id", "short_position_id"].iter().find_map(|k| v[*k].as_str().filter(|x| !x.is_empty())) { Some(id) => want.push(id.to_string()), None => blank.push(&o.symbol) }
        }
        let (held, gone) = (w.ids(), w.liquidated_ids());                                                        // 강제 청산된 것은 엔진이 다음 점검에서 원장을 닫는다
        let lost: Vec<&String> = want.iter().filter(|x| !held.contains(x) && !gone.contains(x)).collect();
        let odd: Vec<&String> = held.iter().filter(|x| !want.contains(x)).collect();
        let say = |what: &str, v: Vec<&String>| (!v.is_empty()).then(|| format!("{what}: {v:?}"));
        let all: Vec<String> = [say("not in the wallet", lost), say("only in the wallet", odd), say("the ledger lacks the wallet's position id", blank)].into_iter().flatten().collect();
        (!all.is_empty()).then(|| format!("start-up reconciliation does not match: {}", all.join("; ")))
    }
    fn quotes(&self) -> Option<&Quotes> { self.live.as_ref().and_then(|l| l.quotes.as_ref()) }
    /// 지금 호가: 라이브 = 시세 서비스, 리플레이 = 합성(HistoricalMarket.get_orderbook).
    /// 못 받으면 빈 호가(Python get_orderbook 과 같음) → 진입은 건너뛰고 청산은 다음에 다시.
    pub fn book(&self, inst_id: &str, sym: &str) -> (Vec<Level>, Vec<Level>) {
        match self.quotes() {
            Some(q) => match q.book(inst_id) {
                Ok(b) if self.still_mine() => b,
                Ok(_) => (vec![], vec![]),
                Err(e) => { eprintln!("order book not received: {e}"); (vec![], vec![]) }
            },
            None => synthetic_book(self.market.price_at(sym, self.clock.time()), self.half_spread, self.depth_usd),
        }
    }
    /// 선물 주문용 호가. None = 지금 주문하면 안 된다(자리를 잃음·확인 실패). 호가를 못 받으면 빈 호가 → 지갑이 현재가로 체결한다(Python paper 는 그 앞에 현물 호가를 한 번 더 본다 — 선물 상장이 확인된 종목만 여기 온다).
    pub fn order_book(&self, inst_id: &str, sym: &str) -> Option<(Vec<Level>, Vec<Level>)> {
        self.try_book(inst_id, sym).unwrap_or_else(|e| { eprintln!("order book not received — using the last price: {e}"); Some((vec![], vec![])) })
    }
    /// 같은 호가인데 못 받은 이유를 돌려준다 — '지금 못 받음'(Err)과 '받았는데 비어 있음 = 거래할 수 없음'을 갈라야 하는 진입용.
    #[allow(clippy::type_complexity)]
    pub fn try_book(&self, inst_id: &str, sym: &str) -> Res<Option<(Vec<Level>, Vec<Level>)>> {
        let Some(q) = self.quotes() else { return Ok(Some(self.book(inst_id, sym))) };
        let b = q.book(inst_id);
        if !self.still_mine() { return Ok(None) }
        b.map(Some)
    }
    /// 주문은 모두 book() 뒤에 난다 → 호가를 받은 그 자리에서 리스를 갱신해 본다(호가 하나가 12초까지 걸려 봉 하나가 만료를 넘길 수 있다).
    /// 잃었거나 확인을 못 하면 빈 호가 = 주문 없음. 잃음은 lost 로 남아 루프가 끝난다.
    fn still_mine(&self) -> bool {
        let Some(Live { lease: Some((e, o)), lost, .. }) = &self.live else { return true };
        if lost.get() { return false }
        match self.ledger().and_then(|l| l.lease_renew(e, o, crate::ledger::now_s())) {
            Ok(true) => true,
            Ok(false) => { lost.set(true); eprintln!("{e}: check just before the order — lease lost, no order sent"); false }
            Err(x) => { eprintln!("lease check just before the order failed, no order sent: {x}"); false }
        }
    }
    /// 시세 서비스가 끊긴 지 몇 초(재생 = 0).
    pub fn md_down_s(&self) -> f64 { self.quotes().map_or(0.0, |q| q.down_s()) }
    /// 하트비트마다 — 보유가 없는 엔진은 시세를 안 물어 끊긴 것을 모른다.
    pub fn md_pulse(&self) { if let Some(q) = self.quotes() { q.pulse() } }
    /// 봉 판단 직전 — 돌아온 시세 서비스를 아직 끊긴 줄 알고 진입을 막으면 그 봉의 매수가 빠진다(판단은 한 번뿐).
    pub fn md_look(&self) { if let Some(q) = self.quotes() { q.look() } }
    /// 한 바퀴의 시작 — 지금 보유한 종목(거래소가 막은 동안에도 직접 물을 것). 반환 = 이번 바퀴를 돌까(must = 미룰 수 없음).
    #[must_use]
    pub fn hold(&self, ids: impl Iterator<Item = String>, must: bool) -> bool { self.quotes().is_none_or(|q| q.round(ids, must)) }
    /// 자리를 잡기 전에 시세가 보이나(held = 원장의 보유 — 있으면 거래소가 막은 동안에도 묻는다). None = 쉬는 바퀴라 안 물었다 → 못 본 것이 아니다, 앞 답이 그대로다.
    pub fn sees_before(&self, eng: &dyn Engine, held: &[String]) -> Option<Res<()>> {
        let s = eng.probe(held);
        self.hold(s.iter().filter(|_| !held.is_empty()).map(|x| x.id.clone()), false).then(|| self.sees_any(&s))
    }
    /// 달러/원 환율. 재생 = 그 시각에 볼 수 있던 고시, live = the market data service (the same function the old Python engine used).
    pub fn fx(&self) -> Res<f64> {
        match self.quotes() { Some(q) => q.fx(), None => self.fx.as_ref().and_then(|t| t.at(self.clock.us())).filter(|r| *r > 0.0).ok_or_else(|| "no exchange rate".into()) }
    }
    /// 틱 감시 가격.
    pub fn price(&self, inst_id: &str, sym: &str) -> Res<f64> {
        match self.quotes() { Some(q) => q.price(inst_id), None => self.market.price_at(sym, self.clock.time()).filter(|p| *p > 0.0).ok_or_else(|| format!("{sym} no price")) }
    }
    /// 펀딩 정산 이력 — 판단 입력용(요율 순위·신호). 못 받으면 빈 목록, 로그에 남긴다. 청산 정산에는 funding_try 를 쓴다.
    pub fn funding(&self, inst_id: &str, sym: &str, start_ms: i64, end_ms: i64) -> Vec<(i64, f64)> {
        self.funding_try(inst_id, sym, start_ms, end_ms).unwrap_or_else(|e| { eprintln!("funding not received: {e}"); vec![] })
    }
    /// 청산 정산용: 못 받은 것을 부른 쪽이 알게 그대로 돌려준다. 부른 쪽은 빈 목록(펀딩 0)으로 닫되 — 청산을 미루지 않는다, Python core/exec/venue.funding_pnl 과 같음 —
    /// 체결이 확인되면 funding_lost 로 알린다.
    pub fn funding_try(&self, inst_id: &str, sym: &str, start_ms: i64, end_ms: i64) -> Res<Vec<(i64, f64)>> {
        match self.quotes() {
            Some(q) => q.funding(inst_id, start_ms, end_ms),
            None => {
                let v = self.funding.get(sym).map_or(&[][..], |v| v);
                let asked = end_ms.min(self.clock.now_ms());
                let last = v.last().map_or(start_ms, |x| x.0);                                       // 자료가 하나도 없으면 물은 처음부터 빈 구간
                if asked > last + FUNDING_GAP_MS {
                    let mut g = self.funding_gaps.borrow_mut();
                    let seen = g.entry(format!("{}:{sym}", inst_id.split(':').next().unwrap_or("").to_lowercase())).or_insert((last, asked));
                    seen.1 = seen.1.max(asked);
                }
                Ok(v.iter().filter(|(t, _)| start_ms <= *t && *t <= asked).copied().collect())       // 아직 오지 않은 정산은 라이브 거래소도 안 준다
            }
        }
    }
    /// 펀딩 이력을 못 받은 채 정산했으면 사람에게 알린다 — 그 거래의 손익(지갑·원장)에 펀딩이 빠졌다.
    pub fn funding_lost(&mut self, engine: &str, sym: &str, fund: &Res<Vec<(i64, f64)>>) {
        if let Err(e) = fund { self.tell(format!("{engine}: {sym} settled with funding 0 because the funding history could not be fetched — funding is missing from this trade's P&L ({e})")) }
    }
    /// 라이브: 한 종목이라도 가격·호가를 지금 받을 수 있나. 하나가 끊겼다고 나머지까지 안 보면 안 된다 — 전부 끊겼을 때만 '못 본다'(오류 = 마지막 까닭)(가격은 WebSocket, 호가는 거래소 요청이라 한쪽만 죽을 수 있다).
    pub fn sees_any(&self, series: &[Series]) -> Res<()> {
        let (Some(q), mut last) = (self.quotes(), Ok(())) else { return Ok(()) };
        for s in series { last = q.price(&s.id).and_then(|_| q.book(&s.id)).map(|_| ()); if last.is_ok() { break } }
        last
    }
    /// 진입 막힘을 Python 과 같은 표에 남긴다(risk_blocks — 화면·일일 보고가 읽는다). 기록 실패는 로그만.
    fn blocked(&self, engine: &str, coin: &str, size: f64, layer: &str, code: &str) {
        eprintln!("entry blocked {coin} {size}: {code}");
        let Some((l, _)) = &self.ledger else { return };
        if let Err(e) = l.record_block(&iso_naive(self.clock.us()), engine, layer, &format!("{coin} ${size:.2}: {code}"), code) { eprintln!("recording the block failed: {e}") }
    }
    pub fn ledger(&self) -> Res<&Ledger> { self.ledger.as_ref().map(|l| &l.0).ok_or_else(|| "no ledger".into()) }
    pub fn engine_paused(&self, engine: &str) -> Res<bool> { self.ledger()?.engine_paused(engine) }

    /// 진입 허가. 리플레이 = 안쪽 위험 관리, 라이브 = 엔진당 포지션 수(안쪽) + 계좌 공유 한도(원장 기준). 반환 = 통과면 예약 번호(라이브).
    pub fn allow(&mut self, engine: &str, coin: &str, size: f64) -> Res<Option<Option<u64>>> {
        if self.waiting(engine) { self.blocked(engine, coin, size, "layer_0", "ORDER_UNKNOWN"); return Ok(None) }      // 앞 주문의 결과를 모르는 동안은 새로 사지 않는다
        let now = self.clock.time();
        let Some(l) = &self.live else { return Ok((self.risk.allow_trade(engine, coin, size, now) == Decision::Allow).then_some(None)) };
        if self.risk.strategy_full(engine) { self.blocked(engine, coin, size, "layer_2", "STRATEGY_POSITIONS_EXCEEDED"); return Ok(None) }
        let a = l.limits.lock().unwrap_or_else(|p| p.into_inner()).handle(&serde_json::json!({"op": "reserve", "engine": engine, "coin": coin, "notional": size, "now": now, "ttl": RESERVE_S}).to_string());
        if a["ok"] == true { return Ok(Some(a["lease"].as_u64())) }
        self.blocked(engine, coin, size, "layer_0", a["code"].as_str().unwrap_or("BAD_REQUEST"));
        Ok(None)
    }
    /// 예약을 놓는다(체결 = 이미 원장에 올라감, 실패 = 해제).
    /// 결과를 모르는 주문이 있으면 두고 만료(RESERVE_S)에 맡긴다 — 놓으면 그사이 다른 엔진이 같은 코인 한도를 넘겨 산다.
    pub fn end_reservation(&self, lease: Option<u64>) {
        if !self.waits.is_empty() { return }
        if let (Some(l), Some(id)) = (&self.live, lease) {
            l.limits.lock().unwrap_or_else(|p| p.into_inner()).handle(&serde_json::json!({"op": "commit", "lease": id, "now": self.clock.time()}).to_string());
        }
    }
    /// close_ms 까지 닫힌 마지막 봉이 시리즈마다(주기가 달라도) 저장돼 있나(라이브 = 저장소를 다시 연다).
    pub fn bars_ready(&mut self, series: &[Series], close_ms: i64, now: f64) -> Res<bool> {
        if let Some(root) = self.live.as_ref().and_then(|l| l.store.clone()) {
            let mut bad: Vec<String> = vec![];             // 한 종목 파일이 깨져도 나머지는 새 봉을 읽는다 — 멈추면 멀쩡한 보유의 청산까지 건너뛴다
            for s in series {
                let key = (s.id.clone(), s.tf.clone());
                match BarStore::open(&root, &s.venue, &s.market, &s.base, &s.tf) { Ok(b) => { self.stores.insert(key, b); } Err(e) => { self.stores.remove(&key); bad.push(e) } }      // 앞서 연 것을 두면 틀린 값(정정 전 봉)으로 판단한다
            }
            if !bad.is_empty() { return Err(bad.join(" · ")) }
        }
        Ok(self.late(series, close_ms, now).is_empty())
    }
    /// 그 봉이 아직 안 온 시리즈.
    pub fn late(&self, series: &[Series], close_ms: i64, now: f64) -> Vec<String> {
        series.iter().filter(|s| !self.stores.get(&(s.id.clone(), s.tf.clone())).is_some_and(|b| b.has(close_ms.div_euclid(b.step) * b.step - b.step, (now * 1000.0) as i64))).map(|s| format!("{} {}", s.id, s.tf)).collect()
    }
    /// 이번에 새로 판단할 시리즈인가 — 다시 판단할 때 제때 온 종목까지 또 보면 같은 신호로 두 번 산다.
    pub fn fresh(&self, inst_id: &str, tf: &str) -> bool { self.arrived.as_ref().is_none_or(|v| v.iter().any(|x| *x == format!("{inst_id} {tf}"))) }
    /// 재생: 그 마감의 봉이 기한을 넘겨 온 시각과 시리즈(다음 마감 전까지 온 것만).
    fn arrivals(&self, series: &[Series], close: i64, bar_s: i64) -> Vec<(f64, String)> {
        let ms = close * 1000;
        series.iter().filter_map(|s| {
            let b = self.stores.get(&(s.id.clone(), s.tf.clone()))?;
            let at = b.came(ms.div_euclid(b.step) * b.step - b.step).filter(|a| *a > ms + crate::store::LATE_WAIT_MS && *a < ms + bar_s * 1000)?;
            Some(((at + 1) as f64 / 1e3, format!("{} {}", s.id, s.tf)))      // +1ms = 초로 바꾸며 깎여도 그 봉이 보이게
        }).collect()
    }
    /// 호가 시각 = SimClock.utcnow(마이크로초).
    pub fn ts_us(&self) -> i64 { self.clock.us() }
    /// 시세 저장소 봉(ReplayBars.candles: 라이브와 같은 대기 규칙, n 봉 창).
    /// 라이브에서 파일을 못 연 시리즈 = 봉 없음(그 종목만 판단하지 않는다 — 알림은 live.rs 가 bars_ready 의 오류로). 오류로 돌리면 한 종목 때문에 엔진 전체가 재시작까지 새 진입을 멈춘다. 재생에서는 자료 빠짐이라 멈춘다.
    pub fn store(&self, inst_id: &str, tf: &str) -> Res<Option<&BarStore>> {
        match self.stores.get(&(inst_id.to_string(), tf.to_string())) {
            None if self.live.is_none() => Err(format!("no such series in the price store: {inst_id} {tf}")),
            st => Ok(st),
        }
    }
    pub fn candles(&self, inst_id: &str, tf: &str, n: i64) -> Res<Vec<Bar>> { Ok(self.store(inst_id, tf)?.map_or(vec![], |st| st.view(self.clock.now_ms(), n))) }
}

/// Past FX rate (the old replay loader's fx_provider): 네이버 = 직전 KST 영업일 마지막 고시, 그 전 구간은 야후(23:50 UTC 수집분까지). (날, 종가) 날짜순.
pub struct FxTable { pub naver: Vec<(i64, f64)>, pub yahoo: Vec<(i64, f64)> }
impl FxTable {
    pub fn at(&self, us: i64) -> Option<f64> {
        const DAY: i64 = 86_400_000_000;
        let last = |t: &[(i64, f64)], day: i64| { let i = t.partition_point(|x| x.0 <= day); (i > 0).then(|| t[i - 1].1) };
        last(&self.naver, (us + 9 * 3_600_000_000).div_euclid(DAY) - 1).or_else(|| last(&self.yahoo, (us - (24 * 60 - 10) * 60_000_000).div_euclid(DAY)))
    }
}

pub struct GuardTarget { pub pid: String, pub inst_id: String, pub symbol: String, pub pos: Pos }

pub const CONTROL_S: f64 = 10.0;        // coordinator control_poll_interval
const HOLE_S: f64 = 300.0;               // 재생: 진입 직후·보유 끝에 1분봉이 이보다 오래 비면 멈춘다(at-engines inputs::gap 의 '빠진 분 5개'와 같게 — 1시간이던 때는 30분 뒤 가격으로 들어갔다)
pub const MARGIN_S: f64 = 60.0;         // coordinator margin_check_interval_s
pub const TRANSFER_POLL_S: f64 = 5.0;   // the old Python engine's _wait_for_deposit
pub const UNSAVED: &str = "could not save a fill — starting again from the ledger";
/// 예약부터 원장 등록까지의 최악(한 다리: 가격·호가 24초 + 원장 쓰기 세 번 × 30초 = 114초)보다 길게. two legs with a transfer can take longer — 그때는 한도가 잠깐 느슨할 뿐. 끝나면 바로 놓으므로(end_reservation) 이 값은 안전망이다.
const RESERVE_S: f64 = 120.0;

pub trait Engine {
    fn name(&self) -> &str;
    fn bar_seconds(&self) -> i64;
    fn on_bar_close(&mut self, cx: &mut Ctx) -> Res<()>;
    fn series(&self) -> Vec<Series>;
    /// 자리를 잡기 전에 가격·호가가 오는지 볼 종목(기본 = 전부). 종목이 많은 엔진은 대표와 보유만 — 거래소 호가 요청이 종목마다 나간다.
    /// held = 원장에 열려 있는 이 엔진의 코인. 복원 전에 부르므로 엔진 안 보유 목록은 아직 비어 있다.
    fn probe(&self, _held: &[String]) -> Vec<Series> { self.series() }
    /// 손절선이 있는 보유(fixed_tick) — 매번 새로 만든다(Python guard_pos 와 같이 판정 상태를 들고 다니지 않음).
    fn guard_targets(&self) -> Vec<GuardTarget>;
    fn guard_close(&mut self, cx: &mut Ctx, pid: &str, reason: Reason) -> Res<()>;
    /// 라이브 틱마다(감시 뒤). 기본 = 할 일 없음.
    fn on_tick(&mut self, _cx: &mut Ctx) -> Res<()> { Ok(()) }
    /// 틱 감시는 없지만 보유 중인 (종목 id, 심볼) — 라이브 루프가 가격이 오는지 본다(오래 끊기면 Python 에 넘긴다).
    fn held(&self) -> Vec<(String, String)> { vec![] }
    /// 라이브 1분마다: 선물 지갑의 교차 청산 점검(났으면 바로 정산). 반환 = 증거금 상태(Python margin_status 모양), 선물이 아니면 None.
    fn margin(&mut self, _cx: &mut Ctx) -> Res<Option<Value>> { Ok(None) }
    /// An engine that judges entries on every tick, not per bar. Replay = every time of the price path.
    fn continuous(&self) -> bool { false }
    /// 결과를 모르는 주문이 있는 동안 틱마다: 멈춘 진입·청산을 다시 부른다(Ctx::send 가 새로 보내지 않고 조회한다).
    fn redo(&mut self, _cx: &mut Ctx) -> Res<()> { Ok(()) }
    /// 이체를 기다리는 중 — 그동안 이 엔진의 다른 일은 멈추고 on_tick 이 도착만 확인한다(재생은 가상 시간 5초씩).
    fn waiting(&self) -> bool { false }
    /// 청산하려는데 주문을 못 내고 있다(가격은 오는데 호가만 끊김) — 오래 가면 루프가 Python 에 넘긴다.
    fn blocked(&self, _now: f64) -> bool { false }
    /// 약 10초마다(코디네이터 control 자리): 자금 재조정.
    fn control(&mut self, _cx: &mut Ctx, _now: f64) -> Res<()> { Ok(()) }
    fn open_ids(&self) -> Vec<String>;
    /// 재시작: 원장 open_positions 의 engine_state → 엔진 포지션(Python restore_generic).
    fn restore(&mut self, rows: &[RestoredOpen]) -> Res<()>;
    /// 재시작: 포지션 말고 원장에서 이어받을 것(연승·이벤트 처리 기록). restore 보다 먼저 부른다.
    fn resume(&mut self, _l: &Ledger) -> Res<()> { Ok(()) }
    /// 미청산 행(원장 open_positions 의 engine·symbol·opened_at·size_usd).
    fn open_rows(&self) -> Vec<Value>;
}

/// 1분 감시 기록(Python guard_log): (시각, 엔진, pid, 사유, 체결가).
pub type GuardLog = Vec<(f64, String, String, &'static str, f64)>;

pub struct Driver {
    pub close_delay: f64,
    gopen: HashMap<(usize, String), f64>,    // 감시 시작 시각(포지션이 처음 보인 이벤트)
    gidx: HashMap<(usize, String), usize>,   // 다음에 볼 1분봉 인덱스
    pub guard_log: GuardLog,
    pub guard_gaps: Vec<(String, String, f64, f64)>,
}

impl Driver {
    pub fn new(close_delay: f64) -> Self {
        Driver { close_delay, gopen: HashMap::new(), gidx: HashMap::new(), guard_log: vec![], guard_gaps: vec![] }
    }

    pub fn run(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, start: f64, end: f64) -> Res<()> {
        cx.clock.set(start);
        if engines.iter().any(|e| e.continuous()) { return self.run_ticks(engines, cx, start, end) }
        let mut last: Vec<i64> = engines.iter().map(|e| bar_index(start, e.bar_seconds(), self.close_delay)).collect();
        let mut times: Vec<f64> = engines.iter().flat_map(|e| crate::clock::bar_times(start, end, e.bar_seconds(), self.close_delay)).collect();
        times.sort_by(|a, b| a.partial_cmp(b).unwrap());
        times.dedup();
        for (k, e) in engines.iter().enumerate() {                 // 복원된 보유 = 시작 시각부터 감시
            for pid in e.open_ids() { self.gopen.insert((k, pid), start); }
        }
        let mut late: Vec<(f64, usize, String)> = vec![];           // 기한을 넘겨 올 봉(시각, 엔진, 시리즈) — 실시간처럼 온 때에 판단한다
        for (k, e) in engines.iter().enumerate() { late.extend(cx.arrivals(&e.series(), last[k] * e.bar_seconds(), e.bar_seconds()).into_iter().filter(|x| x.0 >= start).map(|(at, s)| (at, k, s))) }
        for t in times {
            self.late(engines, cx, &mut late, t)?;
            self.guard(engines, cx, t)?;
            cx.clock.set(t);
            for (k, e) in engines.iter_mut().enumerate() {
                let cur = bar_index(t, e.bar_seconds(), self.close_delay);
                if cur > last[k] {
                    last[k] = cur;
                    e.on_bar_close(cx)?;
                    late.extend(cx.arrivals(&e.series(), cur * e.bar_seconds(), e.bar_seconds()).into_iter().map(|(at, s)| (at, k, s)));
                }
            }
            for (k, e) in engines.iter().enumerate() {
                for pid in e.open_ids() { self.gopen.entry((k, pid)).or_insert(t); }
            }
        }
        self.late(engines, cx, &mut late, end)?;
        self.guard(engines, cx, end)
    }

    /// t 전에 온 늦은 봉을 온 차례로 판단한다.
    fn late(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, late: &mut Vec<(f64, usize, String)>, t: f64) -> Res<()> {
        while let Some((at, k)) = late.iter().map(|x| (x.0, x.1)).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))).filter(|x| x.0 < t) {
            let (now, rest): (Vec<_>, Vec<_>) = std::mem::take(late).into_iter().partition(|x| x.0 == at && x.1 == k);
            *late = rest;
            self.guard(engines, cx, at)?;
            cx.clock.set(at);
            cx.arrived = Some(now.into_iter().map(|x| x.2).collect());
            let r = engines[k].on_bar_close(cx);
            cx.arrived = None;
            r?;
            for pid in engines[k].open_ids() { self.gopen.entry((k, pid)).or_insert(at); }
        }
        Ok(())
    }

    /// Engines that judge on every tick (a pair): 가격 경로의 모든 시각 → 엔진 차례로 on_tick → 코디네이터 주기 작업(증거금 점검 → 재조정).
    fn run_ticks(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, start: f64, end: f64) -> Res<()> {
        if engines.iter().any(|e| !e.continuous()) { return Err("tick engines and bar engines cannot be mixed in one replay".into()) }
        let (mut control, mut margin) = (start, 0.0);
        for t in cx.market.path_times().into_iter().filter(|t| start <= *t && *t <= end) {
            let t = t.max(cx.clock.time());                         // 이체를 기다리며 지나간 시각 — 시계는 되돌리지 않는다
            cx.clock.set(t);
            for e in engines.iter_mut() {
                e.on_tick(cx)?;
                while e.waiting() { cx.clock.advance(TRANSFER_POLL_S); e.on_tick(cx)? }
            }
            if t - control < CONTROL_S { continue }
            control = t;
            if t - margin >= MARGIN_S { margin = t; for e in engines.iter_mut() { e.margin(cx)?; } }
            for e in engines.iter_mut() { e.control(cx, t)? }
        }
        Ok(())
    }

    /// driver._guard_minutes(t): 직전 뒤 ~ t−60 까지 끝난 1분봉을 포지션마다 첫 청산까지, 청산은 분 끝 시각순으로.
    fn guard(&mut self, engines: &mut [Box<dyn Engine>], cx: &mut Ctx, t: f64) -> Res<()> {
        let mut hits: Vec<(f64, usize, String, String, at_core::guard::Exit)> = vec![];
        let held: std::collections::HashSet<String> = engines.iter().flat_map(|e| e.guard_targets()).map(|g| g.symbol).collect();
        for x in &held {
            if cx.minutes.contains_key(x) { continue }
            let Some(files) = cx.minute_files.get(x) else { continue };
            let m = crate::data::read_minutes(files)?;
            if cx.minutes.len() >= 8 { cx.minutes.retain(|k, _| held.contains(k)) }      // 메모리: 지금 안 든 종목은 버린다
            cx.minutes.insert(x.clone(), m);
        }
        for (k, e) in engines.iter().enumerate() {
            for g in e.guard_targets() {
                let key = (k, g.pid.clone());
                let Some(&ent) = self.gopen.get(&key) else { continue };
                let m = cx.minutes.get(&g.symbol).ok_or_else(|| format!("no 1-minute bars: {} — a replay with minute watching does not run over a span without data", g.symbol))?;
                let t0 = &m.t;
                let mut p = g.pos;
                p.entered_at = Some(ent);
                let i = match self.gidx.get(&key) {
                    Some(&i) => i,
                    None => {
                        let i = t0.partition_point(|&x| x < (ent / 60.0).floor() * 60.0);
                        if i >= t0.len() || t0[i] - ent > HOLE_S { return Err(format!("outside the 1-minute bars: {} entry {ent}", g.symbol)) }
                        i
                    }
                };
                let i1 = t0.partition_point(|&x| x <= t - 60.0);
                if i1 >= t0.len() && t - (t0[t0.len() - 1] + 60.0) > HOLE_S {
                    return Err(format!("1-minute bars ended: {} held, data ends {}, event at {t}", g.symbol, t0[t0.len() - 1]));
                }
                for j in i..i1 {
                    if j > i && t0[j] - t0[j - 1] > 3600.0 { self.guard_gaps.push((e.name().into(), g.pid.clone(), t0[j - 1], t0[j])) }
                    let bar = GBar { t: t0[j], o: m.o[j], h: m.h[j], l: m.l[j], c: m.c[j] };
                    if let Some(ex) = evaluate_minute(&mut p, &bar, None).map_err(|e| format!("{e:?}"))? {
                        hits.push((t0[j] + 59.999, k, g.pid.clone(), g.symbol.clone(), ex));
                        break;
                    }
                }
                self.gidx.insert(key, i.max(i1));
            }
        }
        hits.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());        // 안정 정렬 = 같은 분이면 엔진·포지션 순서
        for (ts, k, pid, sym, ex) in hits {
            cx.clock.set(ts);
            cx.market.overrides.insert(sym.clone(), ex.price);
            let r = engines[k].guard_close(cx, &pid, ex.reason);
            cx.market.overrides.remove(&sym);
            r?;
            self.guard_log.push((ts, engines[k].name().to_string(), pid, ex.reason.as_str(), ex.price));
        }
        Ok(())
    }
}

/// Python datetime.isoformat(): naive = "YYYY-MM-DDTHH:MM:SS[.ffffff]", aware(UTC) = 뒤에 "+00:00".
pub fn iso_naive(us: i64) -> String { at_core::fill::py_naive_str(us).replacen(' ', "T", 1) }
pub fn iso_utc(us: i64) -> String { format!("{}+00:00", iso_naive(us)) }

/// isoformat 되읽기(naive = UTC, "+00:00" 만 허용).
pub fn parse_iso(s: &str) -> Res<i64> {
    let bad = || format!("not a time: {s}");
    let b = s.strip_suffix("+00:00").unwrap_or(s);
    let (b, frac) = b.split_once('.').unwrap_or((b, ""));
    if b.len() != 19 || !b.is_ascii() || frac.len() > 6 { return Err(bad()) }
    let n = |r: std::ops::Range<usize>| b[r].parse::<i64>().map_err(|_| bad());
    let (y, mo, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let yy = if mo <= 2 { y - 1 } else { y };                       // days_from_civil(Howard Hinnant)
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let us: i64 = if frac.is_empty() { 0 } else { format!("{frac:0<6}").parse().map_err(|_| bad())? };
    Ok((days * 86_400 + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?) * 1_000_000 + us)
}

/// 실행마다 다른 id 를 가린다(scripts/m89/golden._mask 와 같은 키) — 대조용.
pub fn mask_ids(v: &mut Value) {
    if let Value::Object(o) = v {
        for (k, x) in o.iter_mut() {
            if matches!(k.as_str(), "position_id" | "short_position_id" | "futures_position_id" | "tx_id") { *x = "<id>".into() } else { mask_ids(x) }
        }
    }
}
