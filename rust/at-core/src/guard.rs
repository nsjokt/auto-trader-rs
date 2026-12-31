//! The shared watch rules — an exact port of the old Python `core/exec/guard.py` (same decisions, golden tests/golden/m89/fn/guard.json).
//! Rules: in the minute of entry only the close counts · liquidation (mark price) comes first · of the two orders inside a minute (O-L-H-C, O-H-L-C) the one worse for the position · a gap fills at the open.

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
    /// the loss is larger than the margin (entry/leverage)
    pub bankrupt: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum GuardError {
    /// there is a liq_price but no mark-price 1-minute bar (ValueError in Python)
    MarkRequired,
}

fn sgn(p: &Pos) -> f64 {
    if p.side == Side::Long { 1.0 } else { -1.0 }
}

fn exit(p: &Pos, reason: Reason, price: f64) -> Exit {
    let loss = (p.entry - price) * sgn(p);
    Exit { reason, price, bankrupt: loss >= p.entry / p.leverage }
}

/// Goes through the prices in order. Returns (exit, the trail peak as updated while holding).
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
        // the nearer line is touched first — a stable sort like Python's sorted (on a tie the stop comes first)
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

/// The exit decision for one 1-minute bar. Still holding = Ok(None) (the trail peak is updated in p).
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
        walk(p, &[bar.c])                                   // the extremes before the entry are unknown → only the close
    } else {
        // the order that is worse for the position — on a tie the first (O-L-H-C), like Python's min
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

/// Decision on one live tick (5 seconds). It fills at market, so at price itself. The stop comes before the take-profit.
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
