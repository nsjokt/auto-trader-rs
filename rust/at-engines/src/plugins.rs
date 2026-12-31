//! Strategies put in as files (M107 step 4): `strategies/<name>.pine`. The file is the registration — build.rs converts the folder at build time, there is no list to edit.
//! Being here makes a file a candidate (at-lab judges it) and a registered strategy (registry.rs) that trades on paper only when its config section switches it on (plugin.rs).
pub use at_pine::play::Make;
use at_pine::plugins::Pick;
use at_pine::rt::Script;

/// One file of the folder. why = the reasons it was refused, with line numbers; make = present when there are none. paper = what keeps a usable file from being traded (empty = it can be switched on).
/// long·short·exit·hold = the plot conditions of an indicator() (strategy = false). line = where the file says its name. hash = the content it was built from.
pub struct Plugin {
    pub file: &'static str, pub name: &'static str, pub what: &'static str, pub market: &'static str, pub interval: &'static str,
    pub long: &'static str, pub short: &'static str, pub exit: &'static str, pub hold: usize,
    pub strategy: bool, pub line: u32, pub hash: &'static str, pub why: &'static [&'static str], pub paper: &'static [&'static str], pub make: Option<Make>,
}
/// One instruction file `<name>.llm.md` (M107.4c): the model judges by its text, in a virtual ledger only (at-jobs ledger/words.rs). why = the reasons it was refused.
pub struct Words { pub file: &'static str, pub name: &'static str, pub what: &'static str, pub hash: &'static str, pub text: &'static str, pub why: &'static [&'static str] }
include!(concat!(env!("OUT_DIR"), "/plugins/list.rs"));
include!(concat!(env!("OUT_DIR"), "/candidates.rs"));

/// Top-level config sections that are not strategies. A strategy file of that name would share the section.
pub const SECTIONS: &[&str] = &["account", "accounts", "auto_promote", "data", "deployments", "equity", "isolation", "llm_ledgers", "manual", "mode", "modifiers", "paper_realism", "risk", "strategy_weights", "tick_engine"];
/// First words of the at-lab command line — a strategy of that name could never be called.
pub const COMMANDS: &[&str] = &["list", "plugins", "write", "judge", "data", "pine-survey", "import", "ledger", "llm", "words"];
/// Venue parts of engine names (`<id>_<venue>_<coin>_<interval>`, stock engines `<id>_us`).
const VENUES: &[&str] = &["binance", "okx", "upbit-binance", "us"];

/// Why this file cannot be used: what the build found, or a name that is taken. The one place for it (the registration table here, at-lab's candidates).
pub fn why(p: &Plugin) -> Vec<String> {
    let mut out: Vec<String> = p.why.iter().map(|w| w.to_string()).collect();
    if let Some(t) = free(p.name) { out.push(format!("line {}: name: {:?} is {t}", p.line, p.name)) }
    out
}
/// The same for an instruction file. A script of its name would be another strategy under one name.
pub fn words_why(w: &Words) -> Vec<String> {
    let mut out: Vec<String> = w.why.iter().map(|x| x.to_string()).collect();
    if let Some(t) = free(w.name) { out.push(format!("name: {:?} is {t}", w.name)) }
    if let Some(f) = BUILT.iter().map(|p| (p.name, p.file)).chain(WORDS.iter().filter(|x| x.file != w.file).map(|x| (x.name, x.file))).find(|x| x.0 == w.name) { out.push(format!("there is another file of the same name: {}", f.1)) }
    out
}
/// Is this name still to be had for a new file? None = yes.
pub fn free(name: &str) -> Option<String> { taken(name, &crate::registry::coded().map(|s| s.decl.id).collect::<Vec<_>>(), &BUILT.iter().map(|x| x.name).filter(|n| *n != name).collect::<Vec<_>>()) }
/// coded = ids of the strategies written in Rust, files = names of the other files.
fn taken(name: &str, coded: &[&str], files: &[&str]) -> Option<String> {
    if coded.contains(&name) { return Some("already the name of an operating engine".into()) }
    if SECTIONS.contains(&name) || crate::spec::RETIRED.contains(&name) { return Some("already the name of a config section".into()) }
    if CANDIDATES.contains(&name) { return Some("already the name of a candidate".into()) }
    if COMMANDS.contains(&name) { return Some("already the name of an at-lab command".into()) }
    if name.starts_with("eq_") { return Some("not usable — the settlement writes eq_ into the stock result files".into()) }
    // An engine's strategy is the longest id its name starts with: `a_b` would take the engines `a_binance_…` of `a`
    let mixes = |a: &str, b: &str| b.strip_prefix(a).and_then(|r| r.strip_prefix('_')).is_some_and(|r| VENUES.iter().any(|v| v.starts_with(r) || r.starts_with(v)));
    coded.iter().chain(files).find(|x| mixes(name, x) || mixes(x, name)).map(|x| format!("not usable — the engine names would mix with those of {x}"))
}
/// The usable file of this name.
pub fn find(name: &str) -> Option<&'static Plugin> { BUILT.iter().find(|p| p.name == name && why(p).is_empty()) }
/// For a name nothing answers to: the reason, when it is a refused file.
pub fn refused(name: &str) -> String { BUILT.iter().filter(|p| p.name == name).map(|p| (p.file, why(p))).filter(|x| !x.1.is_empty()).map(|(f, w)| format!(" · strategies/{f} rejected: {}", w.join(" / "))).collect() }
impl Plugin {
    /// The header's conditions of an indicator(); None = a strategy() trades by its own orders.
    pub fn pick(&self) -> Option<Pick> { (!self.strategy).then(|| Pick { long: self.long.into(), short: self.short.into(), exit: self.exit.into(), hold: self.hold }) }
    /// The engine's view of the script. None = a refused file.
    pub fn seat(&self) -> Option<at_pine::play::Seat> { Some(at_pine::play::Seat::new(self.make?, at_runtime::store::tf_ms(self.interval).ok()? as f64 / 1e3, self.pick())) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_name_that_is_taken_or_mixes_with_an_engine_is_refused() {
        let t = |n: &str| taken(n, &["trend", "two_legs"], &["dip", "dip_buy"]).unwrap_or_default();
        for (n, w) in [("trend", "operating engine"), ("manual", "config section"), ("risk", "config section"), ("funding", "config section"), ("plugins", "command"), ("eq_x", "eq_"), ("trend_binance", "those of trend"), ("trend_b", "those of trend"), ("trend_us", "those of trend"), ("trend_okx_dip", "those of trend"), ("dip_u", "those of dip"), ("two", ""), ("two_legs_x", ""), ("trend2", ""), ("my_trend", ""), ("trend_fast", "")] {
            let got = t(n);
            assert!(if w.is_empty() { got.is_empty() } else { got.contains(w) }, "{n}: {got:?}");
        }
        assert!(taken("two", &[], &["two_binance_x"]).is_some() && taken("two_binance_x", &[], &["two"]).is_some());      // both files are told
        for c in CANDIDATES { assert!(taken(c, &[], &[]).is_some_and(|w| w.contains("candidate")), "{c}") }
        assert!(CANDIDATES.contains(&"channel"));      // the build found the list
    }
    /// A section of the config that is neither a strategy nor listed here could be taken over by a file of that name.
    #[test]
    fn every_config_section_is_known() {
        let cfg = at_runtime::yaml::config(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config.yaml")).unwrap();
        let odd: Vec<&String> = cfg.as_object().unwrap().keys().filter(|k| !SECTIONS.contains(&k.as_str()) && !crate::registry::strategies().iter().any(|s| s.decl.id == k.as_str() || s.section() == k.as_str())).collect();
        assert!(odd.is_empty(), "add to SECTIONS: {odd:?}");
    }
}
