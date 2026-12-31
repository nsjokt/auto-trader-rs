//! The calculations the screens show. All input comes as arguments; no file, network or clock is looked at.
pub mod board;
pub mod chart;
pub mod context;
pub mod engine;
pub mod judge;
pub mod magnify;
pub mod ops;
pub mod reasons;
pub mod settled;

/// Rounds to d decimals (rounding the decimal expansion of the binary value — the rule the screens' values have always followed).
pub(crate) fn round(x: f64, d: usize) -> f64 { format!("{x:.d$}").parse().unwrap_or(x) + 0.0 }      // + 0.0 = turns the -0.0 of an empty sum into 0
/// 1234567.8 → 1,234,567.80
pub(crate) fn comma(v: f64, dp: usize) -> String {
    let s = format!("{:.dp$}", v.abs());
    let (i, f) = s.split_once('.').map_or((&s[..], String::new()), |(i, f)| (i, format!(".{f}")));
    i.bytes().enumerate().fold(String::new(), |mut o, (k, b)| { if k > 0 && (i.len() - k) % 3 == 0 { o.push(',') } o.push(b as char); o }) + &f
}
