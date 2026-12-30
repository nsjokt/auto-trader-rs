//! Strategy registration table (M107.1). One record per strategy; every other place asks this table instead of matching on a name.
//! Each strategy has its own section (record `IT` + its config translation) — public ones here, private ones in src/private (M107.2); the list sorts by engine order number.
use crate::spec::{Decl, Place, Plan, Sec, World};
use crate::Daily;
use at_runtime::direct::Fetch;
use at_runtime::ledger::Ledger;
use at_runtime::replay::{Ctx, Engine, Res};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Adds one engine plan: (exchange, coin, interval, weight, name suffix, config section).
pub type Add<'a> = dyn FnMut(&str, &str, String, f64, &str, Sec) + 'a;
pub type Built = Res<(Vec<Box<dyn Engine>>, Ctx)>;

#[derive(Clone, Copy)]
pub struct Strategy {
    pub decl: Decl,
    /// Description per screen language: (language code, one line, a few sentences, name in that language — "" = `decl.label` as it is). Empty = none written yet.
    pub about: &'static [(&'static str, &'static str, &'static str, &'static str)],
    /// Glossary words the description uses (the screen's `?` terms).
    pub terms: &'static [&'static str],
    /// Settlement display names (at-ops settle): (engine or ledger row name, name on the report). Stock engines show their label.
    pub labels: &'static [(&'static str, &'static str)],
    /// Engine-name start the screen drops before its label (at-web ledger.rs label). Empty = nothing dropped.
    pub prefix: &'static str,
    /// Config section laid under this strategy's own; its coin list is read from there.
    pub base: Option<&'static str>,
    /// Key of the coin list inside the section.
    pub coins: &'static str,
    /// Weight keys are per coin (`<id>_<coin>`), not one per strategy.
    pub per_coin: bool,
    /// Config section → engine plans (strategy id, section, weights, add). None = one plan named `<id>_us` (once-a-day stock engine).
    pub plans: Option<fn(&str, &Sec, &Sec, &mut Add) -> Res<()>>,
    /// Plan → spec JSON.
    pub spec: fn(&World, &Plan) -> Res<Value>,
    /// Live engine from a spec (spec, bar store, market data service, limits db).
    pub live: Option<fn(&Value, &Path, &str, &Path) -> Res<(Box<dyn Engine>, Ctx)>>,
    pub replay: Option<Replay>,
    /// Replay inputs checked and gathered before the spec is made (plan, data, start, end, now — seconds).
    pub place: Option<fn(&Plan, &Path, f64, f64, f64) -> Res<Place>>,
    /// First wallet the engine cannot make itself (world, plan, spec, ledger, fetch, spec file existed).
    pub first_wallet: Option<fn(&World, &Plan, &Value, &Ledger, Fetch, bool) -> Res<Option<String>>>,
    /// Market data its replay reads. None = not replayed against the ledger (stock engines).
    pub feed: Option<Feed>,
    /// Parity compares from these deploy times (engine name prefix, UTC) — judgement settings changed then.
    pub since: &'static [(&'static str, &'static str)],
    /// Enters many times a day — parity compares by date.
    pub continuous: bool,
    pub judge: Judge,
    /// Keys of its own config section that set the order size (the config hook asks before they change).
    pub sizes: &'static [&'static str],
    pub screen: Option<Screen>,
    /// Once-a-day engine with a wallet file (spec, data root, wallet file — None = the spec's state_path, fresh).
    pub daily: Option<fn(&Value, &Path, Option<PathBuf>, bool) -> Res<Box<dyn Daily>>>,
}

/// Replay assembly. Specs with the same group share one account (list order = bar close order); `many` = more than one spec allowed.
#[derive(Clone, Copy)]
pub struct Replay { pub group: &'static str, pub many: bool, pub build: fn(&[Value], &Path) -> Built }

/// Shape of the market data a replay reads — data jobs fetch and check by this, never by strategy name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feed {
    /// Binance spot daily bars (+ hourly when `hourly`) and spot 1-minute bars (data/spot1m); signal bars from the store snapshot.
    Spot { hourly: bool },
    /// OKX perp 2h bars and funding; signal bars from the store snapshot.
    Okx,
    /// Binance perp 1h bars, funding and perp 1-minute bars (data/m73 then data/lev1m); signal bars from the store snapshot.
    Perp,
    /// New-listing events, each with perp 1-minute bars over its holding window.
    #[cfg(private)]
    Listings,
    /// Upbit KRW and Binance spot hourly pairs with the USD/KRW rate.
    KrwPair,
}
impl Feed {
    /// Signal bars come from the store snapshot (data/market_snapshot).
    pub fn stored(self) -> bool { matches!(self, Feed::Spot { .. } | Feed::Okx | Feed::Perp) }
    /// Stops are watched on 1-minute bars.
    pub fn minutes(self) -> bool { matches!(self, Feed::Spot { .. } | Feed::Perp) || self.listings() }
    /// Its symbols come from listing notices, not from a coin list.
    pub fn listings(self) -> bool { #[cfg(private)] { self == Feed::Listings } #[cfg(not(private))] { false } }
}

/// Forward judgement rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Judge {
    /// Judged after this many closed trades (or six months).
    Closes(usize),
    /// Its own pre-registered forward judgement (at-jobs judge.rs), its weekly returns compared with the engines whose names start with `vs`.
    Forward { vs: &'static str },
}

/// Chart screen plan: indicator preset, bar interval, venue ("" = two-market hedge), config path of its coin list (empty = recently traded coins).
#[derive(Clone, Copy)]
pub struct Screen { pub preset: &'static str, pub interval: &'static str, pub venue: &'static str, pub coins: &'static [&'static str] }

// what the registration sections below use
use crate::spec::{insts, put, share, SPOT, SPOT_FEE};
use serde_json::json;

/// (engine order, registration) of the public strategies written in Rust; the strategy files (plugin.rs) come after all of these. The private ones (src/private, M107.2) come with their own numbers; the list sorts by them.
static PUBLIC: &[(u16, Strategy)] = &[(40, directional_reg::IT)];
#[cfg(private)]
fn private() -> &'static [(u16, Strategy)] { crate::private::strategies() }
#[cfg(not(private))]
fn private() -> &'static [(u16, Strategy)] { &[] }
/// The strategies written in Rust — without the files, whose names are checked against these.
pub(crate) fn coded() -> impl Iterator<Item = &'static Strategy> { PUBLIC.iter().chain(private()).map(|x| &x.1) }
/// Order numbers of the strategy files start here: always after the engines written in Rust, by file name.
const FILES: u16 = 1000;
static LIST: std::sync::LazyLock<Vec<Strategy>> = std::sync::LazyLock::new(|| {
    let files: Vec<(u16, Strategy)> = crate::plugins::BUILT.iter().filter(|p| crate::plugins::why(p).is_empty()).zip(FILES..).map(|(p, n)| (n, crate::plugin::record(p))).collect();
    let mut l: Vec<&(u16, Strategy)> = PUBLIC.iter().chain(private()).chain(&files).collect();
    l.sort_by_key(|x| x.0);
    if let Some(w) = l.windows(2).find(|w| w[0].0 == w[1].0) { panic!("engine order {} given twice ({} · {})", w[0].0, w[0].1.decl.id, w[1].1.decl.id) }
    l.into_iter().map(|x| x.1).collect()
});

/// Plan the LLM judgement card links a coin chart to (at-web calc/judge.rs) — a spot Binance daily plan.
#[cfg(private)]
pub const JUDGE_CHART: &str = crate::private::JUDGE_CHART;
#[cfg(not(private))]
pub const JUDGE_CHART: &str = "directional";
/// Engine the board's pre-live checklist looks at (at-web read_board.rs checklist).
#[cfg(private)]
pub const LIVE_CHECK: &str = crate::private::LIVE_CHECK;
#[cfg(not(private))]
pub const LIVE_CHECK: &str = "directional_binance_btc_1d";
/// Every registered strategy, in engine order.
pub fn strategies() -> &'static [Strategy] { &LIST }
/// The strategy with this id.
pub fn find(id: &str) -> Option<&'static Strategy> { strategies().iter().find(|s| s.decl.id == id) }
/// The strategy an engine name belongs to — the longest id the name starts with (an id can be the start of another).
pub fn of_engine(name: &str) -> Option<&'static Strategy> { strategies().iter().filter(|s| name.starts_with(s.decl.id)).max_by_key(|s| s.decl.id.len()) }
impl Strategy {
    /// Config section holding its settings and coin list.
    pub fn section(&self) -> &'static str { self.base.unwrap_or(self.decl.id) }
}


// ── directional — trend satellite (public) ──
mod directional_reg {
    use super::*;
    pub(super) const IT: Strategy = Strategy {
        decl: Decl { id: "directional", label: "Trend satellite", legs: SPOT },
        about: &[("en", "Holds the coin while it is above its average", "Buys the coin (spot) when the closing price is above its moving average and sells when it closes below. An emergency stop sells if the price falls 20% from entry.", ""),
        ("ko", "평균선 위에 있는 동안 코인을 들고 있어요", "종가가 이동평균 위면 코인(현물)을 사서 들고, 아래로 마감하면 팔아요. 산 값에서 20% 떨어지면 비상 손절해요.", "추세 위성")],
        terms: &[], prefix: "directional_binance_", labels: &[("directional_binance_btc_1d", "Trend satellite BTC 1D"), ("directional_binance_eth_1d", "Trend satellite ETH 1D")],
        base: None, coins: "coins", per_coin: true,
        plans: Some(plans), spec, live: Some(crate::directional::build_live), replay: Some(Replay { group: "directional", many: true, build: crate::directional::build_replay }),
        place: None, first_wallet: None, feed: Some(Feed::Spot { hourly: false }), since: &[], continuous: false, judge: Judge::Closes(20), sizes: &[],
        screen: Some(Screen { preset: "momentum", interval: "1d", venue: "binance", coins: &["directional", "coins"] }), daily: None,
    };
    fn plans(id: &str, s: &Sec, sw: &Sec, add: &mut Add) -> Res<()> {
        for c in s.list("coins", &["BTC", "ETH"])? {
            add(&s.s("exchange", "binance")?, &c, s.s("interval", "1d")?, share(sw, &format!("{id}_{}", c.to_lowercase()))?, "", s.clone())
        }
        Ok(())
    }
    fn spec(w: &World, p: &Plan) -> Res<Value> { w.directional(p) }
    impl World<'_> {
    fn directional(&self, p: &Plan) -> Res<Value> {
        let s = &p.sec;
        s.only(&[("exchange", json!("binance")), ("market", json!("spot")), ("leverage", json!(1))])?;
        let mut m = self.common(p, ("binance", "paper_spot_binance"), SPOT_FEE)?;
        put(&mut m, json!({"coin": p.coin, "sector": "satellite", "insts": insts("binance", "spot", [&p.coin]), "sma_period": s.i("sma_period", 100)?, "max_position_pct": s.f("max_position_pct", 1.0)?,
                           "catastrophic_sl_pct": s.f("catastrophic_sl_pct", 0.20)?}));
        Ok(m.into())
    }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_are_unique_and_lookups_agree() {
        let mut seen = std::collections::BTreeSet::new();
        for s in strategies() { assert!(seen.insert(s.decl.id), "{} twice", s.decl.id); assert!(std::ptr::eq(find(s.decl.id).unwrap(), s)) }
        assert!(find("no_such").is_none() && of_engine("no_such_x").is_none());
        // every described strategy has English, and every language row has both texts
        for s in strategies() { assert!(s.about.is_empty() || s.about.iter().any(|a| a.0 == "en"), "{}", s.decl.id); assert!(s.about.iter().all(|a| !a.1.is_empty() && !a.2.is_empty())) }
        // the stock engines run once a day and nothing else does
        for s in strategies() { assert_eq!(s.daily.is_some(), s.decl.aux(), "{}", s.decl.id); assert_ne!(s.live.is_some(), s.decl.aux(), "{}", s.decl.id) }
    }
}
