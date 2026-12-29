//! 공통 감시 판정 — `core/exec/guard.py` 를 그대로 옮긴 것(판단 무변경, 골든 tests/golden/m89/fn/guard.json).
//! 규칙: 진입한 분은 종가만 · 강제 청산(마크) 최우선 · 분 안 순서 두 가지(O-L-H-C, O-H-L-C) 중 포지션에 더 나쁜 쪽 · 갭은 시가 체결.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bar {
    pub t: f64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Long,
    Short,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pos {
    pub side: Side,
    pub entry: f64,
    pub stop: Option<f64>,
    pub take_profit: Option<f64>,
    pub liq_price: Option<f64>,
    pub trail_pct: Option<f64>,
    pub trail_peak: Option<f64>,
    pub entered_at: Option<f64>,
    pub leverage: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Liquidation,
    Stop,
    Trail,
    TakeProfit,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::Liquidation => "liquidation",
            Reason::Stop => "stop",
            Reason::Trail => "trail",
            Reason::TakeProfit => "take_profit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exit {
    pub reason: Reason,
    pub price: f64,
    /// 손실이 증거금(entry/leverage)을 넘음
    pub bankrupt: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GuardError {
    /// liq_price 가 있는데 마크 가격 1분봉이 없음(Python ValueError)
    MarkRequired,
}

fn sgn(p: &Pos) -> f64 {
    if p.side == Side::Long { 1.0 } else { -1.0 }
}

fn exit(p: &Pos, reason: Reason, price: f64) -> Exit {
    let loss = (p.entry - price) * sgn(p);
    Exit { reason, price, bankrupt: loss >= p.entry / p.leverage }
}

/// 가격 점들을 차례로 훑는다. 반환 (청산, 보유 시 갱신된 트레일 기준점).
fn walk(p: &Pos, pts: &[f64]) -> (Option<Exit>, Option<f64>) {
    let s = sgn(p);
    let mut peak = p.trail_peak;
    let mut prev: Option<f64> = None;
    for &px in pts {
        let mut lines: Vec<(Reason, f64)> = Vec::with_capacity(2);
        if let Some(st) = p.stop {
            lines.push((Reason::Stop, st));
        }
        if let (Some(tp), Some(pk)) = (p.trail_pct, peak) {
            lines.push((Reason::Trail, pk * (1.0 - s * tp)));
        }
        // 먼저 닿는(가까운) 선부터 — Python sorted 와 같은 안정 정렬(동률이면 손절이 먼저)
        lines.sort_by(|a, b| (-s * a.1).partial_cmp(&(-s * b.1)).unwrap());
        for (reason, lv) in &lines {
            if (px - lv) * s <= 0.0 {
                let fill = match prev {
                    None => px,
                    Some(pv) if (pv - lv) * s <= 0.0 => px,
                    Some(_) => *lv,
                };
                return (Some(exit(p, *reason, fill)), peak);
            }
        }
        if let Some(tp) = p.take_profit {
            if (px - tp) * s >= 0.0 {
                return (Some(exit(p, Reason::TakeProfit, if prev.is_none() { px } else { tp })), peak);
            }
        }
        if let Some(pk) = peak {
            peak = Some(if s > 0.0 { pk.max(px) } else { pk.min(px) });
        }
        prev = Some(px);
    }
    (None, peak)
}

/// 1분봉 하나에 대한 청산 판정. 보유면 Ok(None)(트레일 기준점은 p 에 갱신).
pub fn evaluate_minute(p: &mut Pos, bar: &Bar, mark: Option<&Bar>) -> Result<Option<Exit>, GuardError> {
    let s = sgn(p);
    let entry_minute = matches!(p.entered_at, Some(e) if e > bar.t);
    if let Some(liq) = p.liq_price {
        let m = mark.ok_or(GuardError::MarkRequired)?;
        if entry_minute {
            if (m.c - liq) * s <= 0.0 {
                return Ok(Some(exit(p, Reason::Liquidation, m.c)));
            }
        } else {
            if (m.o - liq) * s <= 0.0 {
                return Ok(Some(exit(p, Reason::Liquidation, m.o)));
            }
            let worst = if s > 0.0 { m.l } else { m.h };
            if (worst - liq) * s <= 0.0 {
                return Ok(Some(exit(p, Reason::Liquidation, liq)));
            }
        }
    }
    let (ex, peak) = if entry_minute {
        walk(p, &[bar.c])                                   // 진입 이전 극값은 모른다 → 종가 한 점
    } else {
        // 두 순서 중 포지션에 더 나쁜 쪽 — Python min 과 같이 동률이면 첫 번째(O-L-H-C)
        let a = walk(p, &[bar.o, bar.l, bar.h, bar.c]);
        let b = walk(p, &[bar.o, bar.h, bar.l, bar.c]);
        let key = |o: &(Option<Exit>, Option<f64>)| s * o.0.map_or(bar.c, |e| e.price);
        if key(&b) < key(&a) { b } else { a }
    };
    if ex.is_none() {
        p.trail_peak = peak;
    }
    Ok(ex)
}

/// 라이브 틱 한 점 판정(5초). 체결은 시장가라 price 그대로. 손절이 익절보다 먼저.
pub fn evaluate_tick(p: &mut Pos, price: f64) -> Option<Exit> {
    let s = sgn(p);
    if let Some(liq) = p.liq_price {
        if (price - liq) * s <= 0.0 {
            return Some(exit(p, Reason::Liquidation, price));
        }
    }
    if let Some(st) = p.stop {
        if (price - st) * s <= 0.0 {
            return Some(exit(p, Reason::Stop, price));
        }
    }
    if let (Some(tp), Some(pk)) = (p.trail_pct, p.trail_peak) {
        if (price - pk * (1.0 - s * tp)) * s <= 0.0 {
            return Some(exit(p, Reason::Trail, price));
        }
    }
    if let Some(tp) = p.take_profit {
        if (price - tp) * s >= 0.0 {
            return Some(exit(p, Reason::TakeProfit, price));
        }
    }
    if let Some(pk) = p.trail_peak {
        p.trail_peak = Some(if s > 0.0 { pk.max(price) } else { pk.min(price) });
    }
    None
}
