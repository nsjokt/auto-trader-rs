//! Paper fills — port of the old Python `exchanges/slippage.py`. As operation puts it together (`exchanges/paper.paper_wrappers`) =
//! LatencyAwareSlippage(TimeBasedLiquidityModel(OrderBookSlippage(impact_extra_pct=0.0005))).
//! Time = epoch microseconds (naive UTC, the clock of the replay). Seed of the latency penalty = CRC32("symbol|time text|OrderSide.BUY").

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level {
    pub price: f64,
    pub size: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FillResult {
    pub avg_price: f64,
    pub filled_quote: f64,
    pub filled_base: f64,
    pub slippage_pct: f64,
    pub levels_consumed: usize,
    pub is_full_fill: bool,
}

const EMPTY: FillResult = FillResult { avg_price: 0.0, filled_quote: 0.0, filled_base: 0.0, slippage_pct: 0.0, levels_consumed: 0, is_full_fill: false };

/// Mid price from the first level of each side (even when that price is ≤ 0, as in the Python OrderBook.mid).
pub fn mid(bids: &[Level], asks: &[Level]) -> f64 {
    match (bids.first(), asks.first()) {
        (Some(b), Some(a)) => (b.price + a.price) / 2.0,
        _ => 0.0,
    }
}

/// OrderBookSlippage.estimate_fill — a buy eats the asks, a sell the bids, from the front. When they run out: price of levels[consumed-1] ± a safety buffer.
pub fn orderbook_fill(bids: &[Level], asks: &[Level], side: Side, target: f64, impact_extra_pct: f64, max_safety_buffer_pct: f64) -> FillResult {
    if target <= 0.0 {
        return EMPTY;
    }
    let levels = if side == Side::Buy { asks } else { bids };
    if levels.is_empty() {
        return EMPTY;
    }
    let m = mid(bids, asks);
    let (mut tq, mut tb, mut consumed, mut remaining) = (0.0f64, 0.0f64, 0usize, target);
    for lv in levels {
        if lv.price <= 0.0 {
            continue;
        }
        if remaining <= 0.0 {
            break;
        }
        let take = (lv.price * lv.size).min(remaining);
        tq += take;
        tb += take / lv.price;
        remaining -= take;
        consumed += 1;
    }
    let is_full = remaining <= 1e-9;
    if !is_full && consumed > 0 {
        let last = levels[consumed - 1].price;           // as in Python: when levels were skipped this may not be the level really filled last
        let synth = if side == Side::Buy { last * (1.0 + max_safety_buffer_pct) } else { last * (1.0 - max_safety_buffer_pct) };
        tq += remaining;
        tb += if synth > 0.0 { remaining / synth } else { 0.0 };
    }
    let mut avg = if tb > 0.0 { tq / tb } else { 0.0 };
    if impact_extra_pct > 0.0 {
        avg *= if side == Side::Buy { 1.0 + impact_extra_pct } else { 1.0 - impact_extra_pct };
        if avg > 0.0 {
            tb = tq / avg;
        }
    }
    let slip = if m > 0.0 { if side == Side::Buy { (avg - m) / m } else { (m - avg) / m } } else { 0.0 };
    FillResult { avg_price: avg, filled_quote: tq, filled_base: tb, slippage_pct: slip, levels_consumed: consumed, is_full_fill: is_full }
}

const KST_HOURLY: [f64; 24] = [0.6, 0.55, 0.55, 0.6, 0.55, 0.55, 0.6, 0.7, 0.85, 1.0, 1.05, 1.0, 0.9, 0.85, 0.9, 1.0, 1.1, 1.15, 1.15, 1.2, 1.25, 1.3, 1.3, 1.2];
const WEEKEND: f64 = 0.7;

/// How much liquidity there is at this time (hour in KST, weekend). ts_us = naive UTC epoch microseconds.
pub fn kst_liquidity_multiplier(ts_us: i64) -> f64 {
    let s = ts_us.div_euclid(1_000_000) + 9 * 3600;
    let (days, sec) = (s.div_euclid(86400), s.rem_euclid(86400));
    let base = KST_HOURLY[(sec / 3600) as usize];
    if (days + 3).rem_euclid(7) >= 5 { base * WEEKEND } else { base }   // 1970-01-01 was a Thursday (Monday = 0)
}

/// TimeBasedLiquidityModel — sizes of the order book times the multiplier, then the base fill (OrderBookSlippage).
pub fn time_based_fill(bids: &[Level], asks: &[Level], ts_us: i64, side: Side, target: f64, impact_extra_pct: f64, max_safety_buffer_pct: f64) -> FillResult {
    let k = kst_liquidity_multiplier(ts_us);
    let sc = |v: &[Level]| v.iter().map(|l| Level { price: l.price, size: l.size * k }).collect::<Vec<_>>();
    orderbook_fill(&sc(bids), &sc(asks), side, target, impact_extra_pct, max_safety_buffer_pct)
}

fn crc32(b: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &x in b {
        c ^= x as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// Python str(naive datetime): "YYYY-MM-DD HH:MM:SS", plus ".ffffff" when there are microseconds.
pub fn py_naive_str(ts_us: i64) -> String {
    let (s, us) = (ts_us.div_euclid(1_000_000), ts_us.rem_euclid(1_000_000));
    let (days, sec) = (s.div_euclid(86400), s.rem_euclid(86400));
    // date = Howard Hinnant's civil_from_days
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (mo <= 2) as i64;
    let base = format!("{y:04}-{mo:02}-{d:02} {:02}:{:02}:{:02}", sec / 3600, sec % 3600 / 60, sec % 60);
    if us != 0 { format!("{base}.{us:06}") } else { base }
}

/// Penalty of LatencyAwareSlippage (a ratio). Same (symbol, time, side) = same value.
pub fn latency_penalty(symbol: &str, ts_us: i64, side: Side, mean_bps: f64, jitter_bps: f64) -> f64 {
    let key = format!("{symbol}|{}|{}", py_naive_str(ts_us), if side == Side::Buy { "OrderSide.BUY" } else { "OrderSide.SELL" });
    let h = crc32(key.as_bytes()) as f64 / 4_294_967_296.0;
    (mean_bps + (h * 2.0 - 1.0) * jitter_bps).max(0.0) / 10000.0
}

/// The paper fill of operation = latency(time of day(order book, impact 0.0005)).
pub fn paper_fill(symbol: &str, bids: &[Level], asks: &[Level], ts_us: i64, side: Side, target: f64, mean_bps: f64, jitter_bps: f64) -> FillResult {
    let f = time_based_fill(bids, asks, ts_us, side, target, 0.0005, 0.005);
    if f.avg_price <= 0.0 || mean_bps <= 0.0 {
        return f;
    }
    let pen = latency_penalty(symbol, ts_us, side, mean_bps, jitter_bps);
    let avg = if side == Side::Buy { f.avg_price * (1.0 + pen) } else { f.avg_price * (1.0 - pen) };
    let base = if avg > 0.0 { f.filled_quote / avg } else { f.filled_base };
    FillResult { avg_price: avg, filled_base: base, slippage_pct: f.slippage_pct + pen, ..f }
}
