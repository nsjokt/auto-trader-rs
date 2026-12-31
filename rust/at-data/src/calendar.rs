//! Stock market calendars: what differs by country (Calendar — implemented in that country's file under venue/) and the arithmetic they share. Day = that market's date counted from 1970-01-01, time = UTC ms.
use at_core::fill::py_naive_str;

pub const DAY_MS: i64 = 86_400_000;
/// No market is closed this many days in a row: a search that finds no session in them is outside the known days.
const LONGEST: usize = 32;

/// One stock market's calendar. No default bodies: what a market does not answer does not compile.
pub trait Calendar: Sync {
    /// The market's own date at an instant.
    fn day_of(&self, ms: i64) -> i64;
    /// The regular session of that day (open, close). A closed day = None.
    fn session(&self, day: i64) -> Option<(i64, i64)>;
    /// How long after the close the daily bar is final.
    fn final_after(&self) -> i64;
    /// The last day its closed days are known for. None = they follow from rules, for ever.
    fn known_to(&self) -> Option<i64>;
}
impl dyn Calendar + '_ {
    pub fn is_open(&self, ms: i64) -> bool { self.session(self.day_of(ms)).is_some_and(|(o, c)| (o..c).contains(&ms)) }
    /// The first open after ms (ms itself excluded).
    pub fn next_open(&self, ms: i64) -> i64 { (self.day_of(ms)..).take(LONGEST).filter_map(|d| self.session(d)).map(|x| x.0).find(|o| *o > ms).unwrap_or(i64::MAX) }
    /// Days until its closed days are no longer known, negative after that. None = never.
    pub fn days_left(&self, ms: i64) -> Option<i64> { Some(self.known_to()? - self.day_of(ms)) }
    /// The latest trading day whose daily bar is final. Past the known days = the last known session (days_left tells).
    pub fn last_done(&self, ms: i64) -> i64 { (0..LONGEST as i64).map(|k| self.known_to().map_or(self.day_of(ms), |to| to.min(self.day_of(ms))) - k).find(|d| self.session(*d).is_some_and(|(_, c)| c + self.final_after() <= ms)).unwrap_or(i64::MIN) }
    /// The opens with lo ≤ open ≤ hi = where a daily stock bar must exist.
    pub fn opens(&self, lo: i64, hi: i64) -> Vec<i64> { (self.day_of(lo)..=self.day_of(hi)).filter_map(|d| self.session(d)).map(|x| x.0).filter(|o| (lo..=hi).contains(o)).collect() }
}

pub fn day(y: i64, m: i64, d: i64) -> i64 {
    // Howard Hinnant days_from_civil
    let y = y - (m <= 2) as i64;
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}
pub fn iso(day: i64) -> String { py_naive_str(day * DAY_MS * 1000)[..10].into() }
pub(crate) fn ymd(day: i64) -> (i64, i64, i64) {
    let s = iso(day);
    let n = |r: std::ops::Range<usize>| s[r].parse().unwrap_or(0);
    (n(0..4), n(5..7), n(8..10))
}
/// Mon = 0 … Sun = 6
pub(crate) fn dow(day: i64) -> i64 { (day + 3).rem_euclid(7) }
/// The first weekday w on or after that day
pub(crate) fn on_or_after(day: i64, w: i64) -> i64 { day + (w - dow(day)).rem_euclid(7) }
