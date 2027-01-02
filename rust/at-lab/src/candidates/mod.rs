//! A candidate = one file (signal function + table of parameters). For a new one, add the file and name it in the two lines below.
//! A candidate file does no fills, costs or file reading and names no symbol (rust/at-engines/tests/house_rules.rs looks).
use crate::data::Bars;
use crate::sim::{Rules, Signals};

/// Public candidates; `all()` lists the private ones (private/, M107.2) first, then these.
pub static ALL: &[&Candidate] = &[
    &channel::IT, &mr_bands::IT, &heikin::IT, &adx_rules::IT, &regression_channel::IT, &dip_to_average::IT, &pivot_lines::IT, &volume_divergence::IT, &funding_jump::IT, &calendar_days::IT, &deep_dip::IT,
];
mod adx_rules;
mod calendar_days;
mod channel;
mod deep_dip;
mod dip_to_average;
mod funding_jump;
mod heikin;
mod mr_bands;
mod pivot_lines;
mod regression_channel;
mod volume_divergence;
pub(crate) mod kit;
#[cfg(private)]
pub(crate) mod private;
#[cfg(private)]
fn private() -> &'static [&'static Candidate] { private::ALL }
#[cfg(not(private))]
fn private() -> &'static [&'static Candidate] { &[] }
/// Candidates written in Rust, private ones first.
pub fn coded() -> impl Iterator<Item = &'static Candidate> { private().iter().chain(ALL).copied() }
/// Every candidate: the coded ones, then the strategy files (strategies/).
pub fn all() -> impl Iterator<Item = &'static Candidate> { coded().chain(crate::plugins::candidates()) }

/// One parameter set. tf = only on this interval ("" = any), p = the values the signal function gets.
pub struct Set { pub name: &'static str, pub tf: &'static str, pub p: [f64; 4], pub rules: Rules }
/// market = only on "spot" or "perp" ("" = both). signal = finished bars → a signal per bar. Signal k is decided from bars up to k only.
pub struct Candidate { pub id: &'static str, pub what: &'static str, pub market: &'static str, pub sets: &'static [Set], pub signal: fn(&Bars, &[f64; 4]) -> Signals }

impl Candidate {
    /// Why this market and interval are not for it.
    pub fn not_for(&self, market: &str, tf: &str) -> Option<String> {
        if !self.market.is_empty() && self.market != market { return Some(format!("the candidate runs only on {}", self.market)) }
        (!self.sets.iter().any(|s| s.tf.is_empty() || s.tf == tf)).then(|| format!("the candidate runs only on {} bars", self.sets.iter().map(|s| s.tf).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>().join("·")))
    }
}
pub fn find(id: &str) -> Option<&'static Candidate> { all().find(|c| c.id == id) }
