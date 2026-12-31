//! Clock and bar boundaries — as the Python core/clock.SimClock (datetime: rounds to microseconds) and core/market_clock.bar_step (coins = no calendar).

/// Virtual clock of the replay. Inside = whole microseconds (the resolution of a Python datetime).
#[derive(Clone, Copy, Debug)]
pub struct SimClock { us: i64 }

/// Python datetime.fromtimestamp(t): split into whole and fraction (modf), fraction × 1e6 rounded half to even.
fn to_us(t: f64) -> i64 {
    let (ip, fp) = (t.trunc(), t.fract());
    let mut ip = ip as i64;
    let mut us = (fp * 1e6).round_ties_even();
    if us >= 1e6 { us -= 1e6; ip += 1 } else if us < 0.0 { us += 1e6; ip -= 1 }
    ip * 1_000_000 + us as i64
}

impl SimClock {
    pub fn new(t: f64) -> Self { SimClock { us: to_us(t) } }
    pub fn set(&mut self, t: f64) { self.us = to_us(t) }
    pub fn advance(&mut self, secs: f64) { self.us += (secs * 1e6).round_ties_even() as i64 }
    /// datetime.timestamp() = microseconds ÷ 1e6 (a correctly rounded division).
    pub fn time(&self) -> f64 { self.us as f64 / 1e6 }
    pub fn now_ms(&self) -> i64 { (self.time() * 1000.0) as i64 }
    pub fn us(&self) -> i64 { self.us }
}

/// Python float // (float_floor_div: built on fmod — at a boundary it can differ from dividing and taking the floor).
pub fn py_floordiv(a: f64, b: f64) -> f64 {
    let m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 && ((b < 0.0) != (m < 0.0)) { div -= 1.0 }
    if div == 0.0 { return 0.0f64.copysign(a / b) }
    let mut fd = div.floor();
    if div - fd > 0.5 { fd += 1.0 }
    fd
}

/// bar_step (engines without a calendar): (now - close_delay) // bar length.
pub fn bar_index(now: f64, bar_s: i64, close_delay: f64) -> i64 { py_floordiv(now - close_delay, bar_s as f64) as i64 }

/// _bar_times of the replay driver: the times k*bs + delay of the bar-close events, from the bar after start up to end.
pub fn bar_times(start: f64, end: f64, bar_s: i64, close_delay: f64) -> Vec<f64> {
    let (k0, k1) = (bar_index(start, bar_s, close_delay) + 1, bar_index(end, bar_s, close_delay));
    (k0..=k1).map(|k| k as f64 * bar_s as f64 + close_delay).collect()
}
