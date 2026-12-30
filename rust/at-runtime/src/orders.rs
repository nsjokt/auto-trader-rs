//! 주문 상태(M93.4-A) — 설계 docs/2026-12-23-m93-oss-order-flow-and-ui.md §4.
//!   원장에 '보내는 중'을 남긴 뒤에만 보낸다 · 증거가 없으면 '모름' · 모름은 조회로만 풀고 다시 보내지 않는다 · 결과는 지갑·포지션과 한 트랜잭션.
//! shortcut: 재시작 = 끝나지 않은 주문을 '안 보냄'으로 닫는다 — paper 는 지갑이 원장에 같이 저장돼 맞지만, 실거래(M93.4-B)는 거래소에 이 id 로 물어야 한다.
use crate::perp::{PerpError, PerpFill};
use crate::replay::{Ctx, Res};
use crate::wallet::{OrderError, SpotFill};
use std::fmt::Debug;
use std::sync::atomic::{AtomicU32, Ordering};

/// 화면이 읽을 때: want·avg_price·fee 의 통화 = 심볼의 견적 통화(KRW-* 원화, 그 밖 USDT) — 섞어 더하지 않는다. 이체 한 건의 두 주문은 position_id 가 같다(paper_tx_…).
/// 열린 줄은 Rust 자리(engine_leases)가 살아 있는 엔진만 믿는다 — 이체 중에 python 으로 바꾸면 sending 으로 남는다(돈은 맞음).
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS orders (id TEXT PRIMARY KEY, engine TEXT NOT NULL, position_id TEXT NOT NULL, instrument_id TEXT NOT NULL, symbol TEXT NOT NULL,
  side TEXT NOT NULL, purpose TEXT NOT NULL, want REAL NOT NULL, unit TEXT NOT NULL, state TEXT NOT NULL, filled REAL, avg_price REAL, fee REAL, venue_order_id TEXT, reason TEXT,
  decided_at TEXT NOT NULL, sent_at TEXT, filled_at TEXT, saved_at TEXT);
CREATE INDEX IF NOT EXISTS orders_open ON orders (engine) WHERE state IN ('sending', 'accepted', 'partial', 'unknown');";

/// 허용 전이(지금 → 갈 수 있는 곳). 끝 = filled · rejected · not_sent. 취소 뒤에도 늦은 체결은 온다.
const MOVES: [(&str, &[&str]); 5] = [
    ("sending", &["accepted", "partial", "filled", "rejected", "not_sent", "unknown"]),
    ("unknown", &["accepted", "partial", "filled", "rejected", "canceled", "not_sent"]),
    ("accepted", &["partial", "filled", "canceled", "unknown"]),
    ("partial", &["partial", "filled", "canceled"]),
    ("canceled", &["partial", "filled"]),
];
pub fn may(from: &str, to: &str) -> bool { MOVES.iter().any(|(f, t)| *f == from && t.contains(&to)) }
/// to 로 갈 수 있는 상태들(SQL IN 목록).
pub fn sources(to: &str) -> String { MOVES.iter().filter(|(_, t)| t.contains(&to)).map(|(f, _)| format!("'{f}'")).collect::<Vec<_>>().join(", ") }

pub const ASK_S: f64 = 5.0;            // 조회 간격
pub const ASKS: u32 = 5;               // 이만큼 물어도 모르면 알린다(그 뒤 SLOW_S 간격으로 계속 묻는다)
const SLOW_S: f64 = 60.0;

/// 보낼 주문. want 의 단위 = quote(금액) · base(수량).
pub struct Order<'a> { pub engine: &'a str, pub pid: &'a str, pub inst: &'a str, pub symbol: &'a str, pub buy: bool, pub why: &'static str, pub want: f64, pub unit: &'static str }

/// 거래소의 대답. paper 는 늘 Filled — 나머지는 시험이 Ctx.venue 로 넣는다.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer { Filled, Partial, Unknown, NoSuchOrder, Refused }
pub type Venue = Box<dyn FnMut(&Order, u32) -> Answer>;      // (주문, 몇 번째 조회인가 — 0 = 보낼 때)

/// 결과를 기다리는 주문.
pub struct Wait { id: String, engine: String, pid: String, symbol: String, buy: bool, why: &'static str, state: &'static str, asks: u32, none: u32, next: f64 }

/// 체결 하나 = (평균가, 수량, 수수료).
pub trait Filled { fn parts(&self) -> [f64; 3]; }
impl Filled for SpotFill { fn parts(&self) -> [f64; 3] { [self.avg_price, self.filled, self.fee] } }
impl Filled for PerpFill { fn parts(&self) -> [f64; 3] { [self.price, self.qty, self.fee] } }
/// 거래소가 거절했거나 주문이 없던 것으로 확인됨.
pub trait Refusal { fn refused() -> Self; }
impl Refusal for OrderError { fn refused() -> Self { OrderError::Refused } }
impl Refusal for PerpError { fn refused() -> Self { PerpError::Refused } }

/// 우리 주문 id: 영문·숫자 32자 안(OKX clOrdId 규칙) — 시각 + 이 프로세스의 순번 + 엔진 이름 해시. 시각은 늘 진짜 시계(가상 시계로 같은 때를 다시 돌면 겹친다).
fn order_id(engine: &str) -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let h = engine.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let us = (crate::ledger::now_s() * 1e6) as i64;
    format!("at{us:x}{:04x}{h:08x}", N.fetch_add(1, Ordering::Relaxed) & 0xffff)
}

impl Ctx {
    /// 이 엔진에 결과를 모르는 주문이 있나.
    pub fn waiting(&self, engine: &str) -> bool { self.waits.iter().any(|w| w.engine == engine) }
    /// 이 포지션의 주문이 결과를 기다리나.
    pub fn waiting_pid(&self, pid: &str) -> bool { self.waits.iter().any(|w| w.pid == pid) }
    fn wall_us(&self) -> i64 { if self.live.as_ref().is_some_and(|l| l.quotes.is_some()) { (crate::ledger::now_s() * 1e6) as i64 } else { self.clock.us() } }

    /// 모든 주문이 지나는 길. fill = 실제로 체결시키는 일(지갑을 바꾼다) — 체결이 확인된 때에만 한 번 부른다.
    /// None = 결과를 모름: 부른 쪽은 같은 일을 나중에 다시 부른다(같은 엔진·목적·종목·방향이면 새로 보내지 않고 조회한다).
    pub fn send<T: Filled, E: Refusal + Debug>(&mut self, o: Order, fill: impl FnOnce(&mut Ctx) -> Res<Result<T, E>>) -> Res<Option<Result<T, E>>> {
        self.usable()?;
        let (now, sent) = (self.clock.time(), crate::replay::iso_naive(self.wall_us()));
        let at = self.waits.iter().position(|w| w.engine == o.engine && w.why == o.why && w.symbol == o.symbol && w.buy == o.buy && (o.why != "close" || w.pid == o.pid));
        let (id, was, asks, mut none) = match at {
            Some(i) => {
                let w = &mut self.waits[i];
                if now < w.next { return Ok(None) }
                w.asks += 1;
                (w.id.clone(), w.state, w.asks, w.none)
            }
            None => {
                let id = order_id(o.engine);
                let lease = self.live.as_ref().filter(|l| l.quotes.is_some()).and_then(|l| l.lease.clone());
                let r = match &self.ledger { Some((l, _)) => l.order_new(&id, &o, &crate::replay::iso_naive(self.clock.us()), &sent, lease), None => Ok(()) };
                self.written(r)?;                                    // 못 남겼으면 보내지 않는다
                (id, "sending", 0, 0)
            }
        };
        let answer = self.venue.as_mut().map_or(Answer::Filled, |v| v(&o, asks));
        none = if answer == Answer::NoSuchOrder && asks > 0 { none + 1 } else { 0 };
        let to = match answer {
            Answer::Filled => "filled",
            Answer::Refused if may(was, "rejected") => "rejected",
            Answer::NoSuchOrder if none >= ASKS && may(was, "not_sent") => "not_sent",      // 접수가 늦을 수 있다 → 끝까지 물어본 뒤에만 믿는다
            Answer::Partial => "partial",
            _ if was == "sending" => "unknown",
            _ => was,
        };
        if matches!(to, "unknown" | "partial") {                     // 다 채워질 때까지는 끝이 아니다
            if to != was { self.order_set(&id, to, None)? }
            let next = now + if asks >= ASKS { SLOW_S } else { ASK_S };
            match at {
                Some(i) => { let w = &mut self.waits[i]; (w.state, w.next, w.none) = (to, next, none) }
                None => self.waits.push(Wait { id, engine: o.engine.into(), pid: o.pid.into(), symbol: o.symbol.into(), buy: o.buy, why: o.why, state: to, asks, none, next }),
            }
            if asks == ASKS { self.tell(format!("{} {} order: result still unknown after asking {asks} times — new entries stopped, still checking", o.symbol, if o.buy { "buy" } else { "sell" })) }
            return Ok(None);
        }
        if let Some(i) = at { self.waits.remove(i); }
        if to != "filled" { self.order_set(&id, to, Some("exchange answer".into()))?; return Ok(Some(Err(E::refused()))) }
        let r = fill(self)?;
        match &r {
            Ok(x) => { let (p, t) = (x.parts(), crate::replay::iso_naive(self.wall_us())); if let Some((l, _)) = &self.ledger { l.order_filled(&id, o.pid, p, &t) } }
            Err(e) => self.order_set(&id, "rejected", Some(format!("{e:?}")))?,
        }
        Ok(Some(r))
    }
    fn order_set(&mut self, id: &str, to: &str, reason: Option<String>) -> Res<()> {
        let r = match &self.ledger { Some((l, _)) => l.order_set(id, to, reason), None => Ok(()) };
        self.written(r)
    }
}
