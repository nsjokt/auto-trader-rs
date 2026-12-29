//! 시계·봉 경계 — Python core/clock.SimClock(datetime: 마이크로초 반올림) · core/market_clock.bar_step(코인 = 달력 없음).

/// 리플레이 가상 시계. 내부 = 마이크로초 정수(Python datetime 과 같은 해상도).
#[derive(Clone, Copy, Debug)]
pub struct SimClock { us: i64 }

/// Python datetime.fromtimestamp(t): 정수부·소수부(modf)로 나눠 소수부×1e6 을 짝수 반올림.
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
    /// datetime.timestamp() = 마이크로초 ÷ 1e6(정확히 반올림된 나눗셈).
    pub fn time(&self) -> f64 { self.us as f64 / 1e6 }
    pub fn now_ms(&self) -> i64 { (self.time() * 1000.0) as i64 }
    pub fn us(&self) -> i64 { self.us }
}

/// Python float // (float_floor_div: fmod 기반 — 나눗셈 후 floor 와 경계에서 다를 수 있다).
pub fn py_floordiv(a: f64, b: f64) -> f64 {
    let m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 && ((b < 0.0) != (m < 0.0)) { div -= 1.0 }
    if div == 0.0 { return 0.0f64.copysign(a / b) }
    let mut fd = div.floor();
    if div - fd > 0.5 { fd += 1.0 }
    fd
}

/// bar_step(달력 없는 엔진): (now - close_delay) // 봉길이.
pub fn bar_index(now: f64, bar_s: i64, close_delay: f64) -> i64 { py_floordiv(now - close_delay, bar_s as f64) as i64 }

/// 리플레이 드라이버 _bar_times: start 다음 봉부터 end 까지 봉 마감 이벤트 시각 k*bs + delay.
pub fn bar_times(start: f64, end: f64, bar_s: i64, close_delay: f64) -> Vec<f64> {
    let (k0, k1) = (bar_index(start, bar_s, close_delay) + 1, bar_index(end, bar_s, close_delay));
    (k0..=k1).map(|k| k as f64 * bar_s as f64 + close_delay).collect()
}
