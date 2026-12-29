//! 화면이 보여 주는 계산. 입력은 모두 인자로 받고 파일·네트워크·시계를 보지 않는다.
pub mod board;
pub mod chart;
pub mod context;
pub mod engine;
pub mod judge;
pub mod magnify;
pub mod ops;
pub mod reasons;
pub mod settled;

/// 소수 d 자리 반올림(이진 값 그대로의 십진 전개를 반올림 — 화면이 받던 값과 같은 규칙).
pub(crate) fn round(x: f64, d: usize) -> f64 { format!("{x:.d$}").parse().unwrap_or(x) + 0.0 }      // + 0.0 = 빈 합의 -0.0 을 0 으로
/// 1234567.8 → 1,234,567.80
pub(crate) fn comma(v: f64, dp: usize) -> String {
    let s = format!("{:.dp$}", v.abs());
    let (i, f) = s.split_once('.').map_or((&s[..], String::new()), |(i, f)| (i, format!(".{f}")));
    i.bytes().enumerate().fold(String::new(), |mut o, (k, b)| { if k > 0 && (i.len() - k) % 3 == 0 { o.push(',') } o.push(b as char); o }) + &f
}
