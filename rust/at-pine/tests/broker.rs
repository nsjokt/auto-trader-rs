//! The paper broker — right answers = worked out by hand (rules from the TradingView help and results). Net profits of real strategies are compared by at-lab pine-survey --gt.
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::Bar;

const N: f64 = f64::NAN;
const NO: [f64; 4] = [N; 4];
const FLAT: [f64; 3] = [N; 3];
fn conf() -> Conf { Conf { capital: 1000.0, size: Size::Fixed, qty: 1.0, pyramid: 1.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0; 2], any: false, v6: true, tick: 0.01, lot: 0.001, point: 1.0 } }
/// Runs bars [open, high, low, close] and calls script(bar number) on each.
fn play(c: Conf, bars: &[[f64; 4]], mut script: impl FnMut(usize, &mut Broker)) -> Broker {
    let mut b = Broker::new(c);
    for (k, x) in bars.iter().enumerate() { b.on_bar(Bar { t: k as f64, o: x[0], h: x[1], l: x[2], c: x[3], v: 1.0 }, k as f64); script(k, &mut b); b.after() }
    b
}
/// Closed trades (side, quantity, entry bar, entry price, exit bar, exit price).
fn trades(b: &Broker) -> Vec<(f64, f64, f64, f64, f64, f64)> { let r = |x: f64| (x * 1e6).round() / 1e6; b.closed.iter().map(|t| (t.dir, r(t.qty), t.entry_bar, r(t.entry), t.exit_bar, r(t.exit))).collect() }
fn long(b: &mut Broker) { b.entry("L", true, N, N, N, "", 0.0) }
const FLAT10: [f64; 4] = [10.0; 4];

#[test]
fn market_orders_fill_at_the_next_open_or_at_the_close() {
    let bars = [FLAT10, [11.0, 12.0, 10.0, 11.0], [11.0, 13.0, 11.0, 12.0], [14.0; 4]];
    let go = |on_close| play(Conf { on_close, ..conf() }, &bars, |k, b| match k { 0 => long(b), 2 => b.close("L", N, N, false, 0), _ => {} });
    assert_eq!(trades(&go(false)), [(1.0, 1.0, 1.0, 11.0, 3.0, 14.0)]);
    assert_eq!(trades(&go(true)), [(1.0, 1.0, 0.0, 10.0, 2.0, 12.0)]);
    assert_eq!((go(false).net, go(false).equity()), (3.0, 1003.0));
}

/// The extreme nearer to the open comes first.
#[test]
fn inside_a_bar_the_nearer_extreme_comes_first() {
    let go = |bar: [f64; 4]| trades(&play(conf(), &[FLAT10, [11.0; 4], bar], |k, b| { if k == 0 { long(b) } if k == 1 { b.exit("X", "L", N, N, [N, 13.0, N, 10.0], FLAT) } }))[0].5;
    assert_eq!(go([12.0, 13.5, 9.0, 10.0]), 13.0);      // 1.5 to the high < 3 to the low
    assert_eq!(go([11.0, 14.0, 9.5, 12.0]), 10.0);      // 1.5 to the low < 3 to the high
    assert_eq!(go([9.0, 14.0, 8.5, 12.0]), 9.0);        // opens beyond the stop line = the open
    assert_eq!(go([15.0, 16.0, 9.5, 12.0]), 15.0);      // opens beyond the limit = the open (a better price)
}

/// A stop is alive on the entry bar too (when placed with the entry).
#[test]
fn an_exit_placed_with_the_entry_works_on_the_entry_bar() {
    let b = play(conf(), &[FLAT10, [10.0, 12.0, 8.0, 11.0], FLAT10], |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [N, N, 100.0, N], FLAT) });
    assert_eq!(trades(&b), [(1.0, 1.0, 1.0, 10.0, 1.0, 9.0)]);      // stop of 100 ticks = 1.0
}

#[test]
fn trailing_stop_follows_the_best_price_after_it_is_armed() {
    let bars = [[100.0; 4], [100.0, 104.0, 99.0, 103.0], [101.0, 110.0, 100.0, 104.0]];
    let go = |bars: &[[f64; 4]]| trades(&play(conf(), bars, |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, NO, [N, 500.0, 200.0]) }));
    assert_eq!(go(&bars), [(1.0, 1.0, 1.0, 100.0, 2.0, 108.0)]);     // comes on at 105, follows to 110, then −2
    assert_eq!(go(&bars[..2]), []);                                   // 104 does not switch it on yet
}

#[test]
fn pyramiding_limits_entries_in_one_direction() {
    let bars = [FLAT10; 6];
    let go = |p| play(Conf { pyramid: p, ..conf() }, &bars, |k, b| b.entry(["A", "B", "C", "D", "E", "F"][k], true, N, N, N, "", 0.0));
    assert_eq!((go(1.0).size(), go(0.0).size(), go(3.0).size()), (1.0, 1.0, 3.0));
}

#[test]
fn an_opposite_entry_closes_and_reverses_but_order_only_nets() {
    let bars = [FLAT10, [11.0; 4], [12.0; 4], [12.0; 4]];
    let b = play(conf(), &bars, |k, b| match k { 0 => long(b), 1 => b.entry("S", false, 2.0, N, N, "", 0.0), _ => {} });
    assert_eq!((trades(&b), b.size()), (vec![(1.0, 1.0, 1.0, 11.0, 2.0, 12.0)], -2.0));
    let b = play(conf(), &bars, |k, b| match k { 0 => long(b), 1 => b.order("S", false, 0.4, N, N, "", 0.0), _ => {} });
    assert_eq!((trades(&b), b.size()), (vec![(1.0, 0.4, 1.0, 11.0, 2.0, 12.0)], 0.6));
}

#[test]
fn percent_of_equity_leaves_room_for_the_fee_and_rounds_down() {
    let b = play(Conf { size: Size::Equity, qty: 100.0, fee_value: 1.0, ..conf() }, &[FLAT10, FLAT10], |k, b| if k == 0 { long(b) });
    assert!((b.size() - 99.009).abs() < 1e-9, "{}", b.size());        // 1000 ÷ (10 × 1.01) = 99.0099…
    let b = play(Conf { size: Size::Cash, qty: 55.0, ..conf() }, &[FLAT10, FLAT10], |k, b| if k == 0 { long(b) });
    assert_eq!(b.size(), 5.5);
}

#[test]
fn partial_exits_reserve_their_share_of_the_entry() {
    let bars = [FLAT10, FLAT10, [10.0, 11.0, 10.0, 11.0], [11.0, 13.0, 11.0, 12.0]];
    let b = play(conf(), &bars, |k, b| if k == 0 { long(b); b.exit("A", "L", N, 40.0, [N, 11.0, N, 5.0], FLAT); b.exit("B", "L", N, 100.0, [N, 13.0, N, 5.0], FLAT) });
    assert_eq!(trades(&b), [(1.0, 0.4, 1.0, 10.0, 2.0, 11.0), (1.0, 0.6, 1.0, 10.0, 3.0, 13.0)]);
    // shares are counted from the first quantity bought: two of 50% close it all
    assert_eq!(play(conf(), &bars, |k, b| if k == 0 { long(b); b.exit("A", "L", N, 50.0, [N, 11.0, N, N], FLAT); b.exit("B", "L", N, 50.0, [N, 13.0, N, N], FLAT) }).size(), 0.0);
}

#[test]
fn slippage_hurts_market_and_stop_fills_but_not_limits() {
    let c = || Conf { slip: 10.0, ..conf() };      // 0.10
    let bars = [FLAT10, FLAT10, [10.0, 12.0, 10.0, 12.0]];
    let go = |lv: [f64; 4], bars: &[[f64; 4]]| trades(&play(c(), bars, |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, lv, FLAT) }))[0];
    assert_eq!(go([N, 11.0, N, N], &bars), (1.0, 1.0, 1.0, 10.1, 2.0, 11.0));
    assert_eq!(go([N, N, N, 9.0], &[FLAT10, FLAT10, [10.0, 10.0, 8.0, 8.0]]), (1.0, 1.0, 1.0, 10.1, 2.0, 8.9));
}

#[test]
fn pending_price_orders_cancel_and_oca() {
    let bars = [FLAT10, [10.0, 10.0, 9.0, 10.0], [10.0, 12.0, 10.0, 12.0]];
    let both = |cancel: bool| play(Conf { pyramid: 5.0, ..conf() }, &bars, move |k, b| { if k == 0 { b.entry("A", true, 1.0, 9.5, N, "g", 1.0); b.entry("B", true, 1.0, N, 11.0, "g", 1.0) } if k == 0 && cancel { b.cancel("A") } });
    assert_eq!((both(false).open.len(), both(false).avg()), (1, 9.5));      // when one fills, the same group is cancelled
    assert_eq!((both(true).open.len(), both(true).avg()), (1, 11.0));
}

/// Margin 100%: without the money to buy it does not enter, and when a short is pushed far, four times the missing amount is closed right there.
#[test]
fn margin_refuses_and_calls() {
    let c = || Conf { margin: [100.0; 2], ..conf() };
    assert_eq!(play(c(), &[FLAT10, FLAT10], |k, b| if k == 0 { b.entry("L", true, 101.0, N, N, "", 0.0) }).size(), 0.0);
    let b = play(c(), &[FLAT10, FLAT10, [10.0, 12.0, 10.0, 11.0]], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0) });
    // at 12 equity is 1000 − 180 = 820, needed 1080 → short of 260 ÷ 12 = 21.666 → ×4 = 86.664
    assert_eq!((b.margin_calls, trades(&b)), (1, vec![(-1.0, 86.664, 1.0, 10.0, 2.0, 12.0)]));
}

/// A market order that reverses: short of money already when placed, it only closes the other side; fine when placed but short at the fill price, it is refused as a whole (the other side and its exit stay, but the exit rests until it is placed again).
#[test]
fn a_reversal_that_cannot_be_paid_for() {
    let c = || Conf { margin: [100.0; 2], ..conf() };
    let go = |q: f64, third: [f64; 4], again: bool| play(c(), &[FLAT10, FLAT10, FLAT10, third, [9.0; 4]], |k, b| match k {
        0 => long(b),
        1 => b.exit("X", "L", N, N, [N, 10.4, N, N], FLAT),
        2 => { b.entry("S", false, q, N, N, "", 0.0); if again { b.close("L", N, N, false, 0) } }
        _ => {}
    });
    assert_eq!((trades(&go(101.0, [10.2; 4], false)).len(), go(101.0, [10.2; 4], false).size()), (1, 0.0));
    // 100 × 10.5 = 1050 > 1000.5. Even though the high of 10.6 passes the target of 10.4, that exit is resting. A close placed with it is gone too
    for again in [false, true] { let b = go(100.0, [10.5, 10.6, 10.0, 10.0], again); assert_eq!((trades(&b), b.size()), (vec![], 1.0)); }
    assert_eq!(go(90.0, [10.5; 4], false).size(), -90.0);
}

/// An exit that names an entry also applies to a reversing entry not filled yet; one without a name only to the present position.
#[test]
fn an_exit_named_for_a_pending_reversal_is_live_on_its_bar() {
    let go = |from: &'static str| trades(&play(conf(), &[FLAT10, FLAT10, [10.0, 12.0, 10.0, 11.0]], |k, b| match k { 0 => long(b), 1 => { b.entry("S", false, N, N, N, "", 0.0); b.exit("X", from, N, N, [N, N, N, 11.5], FLAT) } _ => {} }));
    assert_eq!(go("S"), [(1.0, 1.0, 1.0, 10.0, 2.0, 10.0), (-1.0, 1.0, 2.0, 10.0, 2.0, 11.5)]);
    assert_eq!(go("").len(), 1);
}

/// A priced entry fixes the amount to reverse when it is placed: if the other side is closed meanwhile, it opens that much more. A market order looks at the fill.
#[test]
fn a_priced_reversal_freezes_what_it_has_to_close() {
    let go = |stop: f64| play(conf(), &[FLAT10, FLAT10, [10.0, 11.5, 10.0, 11.0]], |k, b| match k { 0 => b.entry("S", false, N, N, N, "", 0.0), 1 => { b.entry("L", true, N, N, stop, "", 0.0); b.close("S", N, N, false, 0) } _ => {} }).size();
    assert_eq!((go(11.0), go(N)), (2.0, 1.0));
}

/// A later close-all does not close again a position an earlier order has already reversed.
#[test]
fn close_all_placed_before_a_reversal_filled_does_not_close_the_new_side() {
    let b = play(conf(), &[FLAT10; 4], |k, b| match k { 0 => long(b), 1 => { b.entry("S", false, N, N, N, "", 0.0); b.close_all(false, 0) } _ => {} });
    assert_eq!((b.closed.len(), b.size()), (1, -1.0));
}

/// The trailing distance is cut to whole ticks; not written, it is 0 (closes right at the price where it comes on).
#[test]
fn trailing_offset_is_whole_ticks_and_defaults_to_zero() {
    let bars = [[100.0; 4], [100.0, 104.0, 99.0, 103.0], [101.0, 110.0, 100.0, 104.0]];
    let go = |off: f64, stop: f64| trades(&play(conf(), &bars, |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [N, N, N, stop], [N, 500.0, off]) }))[0].5;
    assert_eq!((go(200.9, N), go(N, 50.0)), (108.0, 105.0));
}

/// The fee of entering is taken off the equity from then on: capital 1000, 1% of 90 × 10 = 9.
#[test]
fn the_entry_fee_is_paid_when_the_trade_opens() {
    let c = Conf { fee_value: 1.0, margin: [100.0; 2], ..conf() };
    let b = play(c.clone(), &[FLAT10, FLAT10], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0) });
    assert_eq!((b.net, b.equity(), b.paid()), (-9.0, 991.0, 9.0));
    assert_eq!(b.profit_open(&b.open[0]), -18.0);      // with the fee of closing now
    // at 12: 991 − 180 = 811, needed 1080 → 269 ÷ 12 = 22.416 → ×4 = 89.664
    assert_eq!(trades(&play(c, &[FLAT10, FLAT10, [10.0, 12.0, 10.0, 11.0]], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0) }))[0].1, 89.664);
}

/// Several closes of one name on one bar: v6 takes a share of the first quantity for each place in the script, v5 only the last one (up to what the earlier one would leave).
#[test]
fn partial_closes_on_one_bar_stack_in_v6_only() {
    let go = |v6, sites: [usize; 2], q: [f64; 2]| play(Conf { v6, qty: 10.0, ..conf() }, &[FLAT10; 4], |k, b| match k { 0 => long(b), 1 => for i in 0..2 { b.close("L", q[i], N, false, sites[i]) }, _ => {} }).size();
    assert_eq!(go(true, [1, 2], [3.0, 4.0]), 3.0);
    assert_eq!(go(true, [1, 1], [3.0, 4.0]), 6.0);
    assert_eq!(go(false, [1, 2], [3.0, 4.0]), 6.0);
    assert_eq!(go(true, [1, 1], [8.0, 3.0]), 7.0);      // v6 does not have v5's rule about what is left
    assert_eq!([go(false, [1, 2], [3.0, N]), go(false, [1, 2], [N, 3.0])], [3.0, 0.0]);
}

/// immediately = true: it closes at that bar's close, and the size the script sees stays the same until the bar ends.
#[test]
fn an_immediate_close_settles_after_the_script() {
    let mut seen = vec![];
    let b = play(conf(), &[FLAT10, FLAT10, [10.0, 12.0, 9.0, 11.0], FLAT10], |k, b| { if k == 0 { long(b) } if k == 2 { b.close("L", N, N, true, 0) } seen.push(b.size()) });
    assert_eq!((seen, b.closed[0].exit, b.closed[0].exit_bar), (vec![0.0, 1.0, 1.0, 0.0], 11.0, 2.0));
}

/// pyramiding counts the entries with a share left, not the number of trades.
#[test]
fn pyramiding_counts_entries_that_still_have_a_share() {
    // with A 2 + B 1, closing B closes 1 of A by FIFO: still two trades, but only A has a share left → one more can enter
    let go = |second: &'static str| play(Conf { pyramid: 2.0, ..conf() }, &[FLAT10; 5], |k, b| match k {
        0 => { b.entry("A", true, 2.0, N, N, "", 0.0); b.entry("B", true, 1.0, N, N, "", 0.0) }
        1 => b.close(second, 1.0, N, false, 0),
        2 => b.entry("C", true, 5.0, N, N, "", 0.0),
        _ => {}
    }).size();
    assert_eq!((go("B"), go("A")), (7.0, 2.0));
}

/// When a cancelled exit is placed again, its trailing stop comes on from the beginning.
#[test]
fn a_cancelled_trailing_exit_forgets_that_it_was_armed() {
    let bars = [FLAT10, FLAT10, [10.0, 14.0, 10.0, 13.8], [13.0; 4], [13.0, 13.0, 12.7, 12.7]];
    let go = |cancel| play(conf(), &bars, |k, b| {
        if k == 0 { long(b) }
        if k >= 1 { b.exit("X", "L", N, N, NO, [11.0, N, 50.0]) }
        if k == 2 && cancel { b.cancel("X") }
    }).size();
    assert_eq!((go(false), go(true)), (0.0, 1.0));
}

/// A trailing stop placed again on every bar with a newly computed activation forgets the high of the bar before and starts from the close of the bar it was placed on. When only the distance changes, the high goes on.
#[test]
fn a_moved_activation_restarts_the_trail_from_the_close() {
    let bars = [FLAT10, [10.0, 14.0, 10.0, 13.8], [13.8, 13.8, 13.0, 13.0]];
    let go = |points: [f64; 2], off: [f64; 2]| trades(&play(conf(), &bars, |k, b| { if k == 0 { long(b) } if k < 2 { b.exit("X", "L", N, N, NO, [N, points[k], off[k]]) } })).last().map(|t| t.5);
    assert_eq!([go([100.0, 100.0], [50.0, 50.0]), go([100.0, 101.0], [50.0, 50.0]), go([100.0, 100.0], [50.0, 70.0])], [Some(13.5), Some(13.3), Some(13.3)]);
    // when the close of that bar does not reach the activation, it comes on when touched on the next bar
    assert_eq!(go([100.0, 390.0], [50.0, 50.0]), None);
}

/// Even on a bar whose high is its close, the margin of a short is checked when the high is reached — before the target.
#[test]
fn the_margin_is_checked_at_a_high_that_is_also_the_close() {
    let b = play(Conf { margin: [100.0; 2], ..conf() }, &[FLAT10, [10.0, 10.5, 8.0, 10.5]], |k, b| if k == 0 { b.entry("S", false, 100.0, N, N, "", 0.0); b.exit("X", "S", N, N, [N, 9.0, N, N], FLAT) });
    // at 10.5 equity is 950, needed 1050 → 100 ÷ 10.5 = 9.523 → ×4 = 38.092
    assert_eq!(trades(&b), [(-1.0, 38.092, 1.0, 10.0, 1.0, 10.5), (-1.0, 61.908, 1.0, 10.0, 1.0, 9.0)]);
}

/// Whether a new entry adds or reverses is judged by the position after the market orders already placed are filled: with a close placed first, a stop entry on the same side has room too.
#[test]
fn an_entry_after_a_pending_close_has_room() {
    let bars = [FLAT10, FLAT10, [10.0, 10.0, 9.0, 9.0]];
    let go = |first: bool| trades(&play(conf(), &bars, |k, b| match k {
        0 => b.entry("S", false, N, N, N, "", 0.0),
        1 => { if first { b.close_all(false, 0) } b.entry("S", false, N, N, 9.5, "", 0.0); if !first { b.close_all(false, 0) } }
        _ => b.close_all(true, 0),
    }));
    assert_eq!(go(true), [(-1.0, 1.0, 1.0, 10.0, 2.0, 10.0), (-1.0, 1.0, 2.0, 9.5, 2.0, 9.0)]);
    assert_eq!(go(false).len(), 1);
    // with a reversing market order placed first, the stop entry reverses the new side again
    let b = play(conf(), &bars, |k, b| match k { 0 => b.entry("S", false, N, N, N, "", 0.0), 1 => { b.entry("L", true, 2.0, N, N, "", 0.0); b.entry("T", false, 1.0, N, 9.5, "", 0.0) } _ => {} });
    assert_eq!((trades(&b), b.size()), (vec![(-1.0, 1.0, 1.0, 10.0, 2.0, 10.0), (1.0, 2.0, 2.0, 10.0, 2.0, 9.5)], -1.0));
}

/// With a price and ticks written together, v5 takes only the price, v6 whichever is touched first.
#[test]
fn a_price_and_ticks_together() {
    let go = |v6| trades(&play(Conf { v6, ..conf() }, &[FLAT10, FLAT10, [10.0, 11.0, 10.0, 11.0]], |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [50.0, 12.0, N, N], FLAT) }));
    assert_eq!((go(false), go(true)), (vec![], vec![(1.0, 1.0, 1.0, 10.0, 2.0, 10.5)]));
}

/// When the open jumps over the stop, the stop comes before the margin: all is closed by the stop and there is no margin call.
#[test]
fn a_gap_through_the_stop_beats_the_margin_call() {
    let b = play(Conf { margin: [100.0; 2], ..conf() }, &[FLAT10, FLAT10, [12.0; 4]], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0); b.exit("X", "S", N, N, [N, N, N, 11.0], FLAT) });
    assert_eq!((b.margin_calls, trades(&b)), (0, vec![(-1.0, 90.0, 1.0, 10.0, 2.0, 12.0)]));
}

/// A priced entry on the other side is not placed at all when the money is short — the earlier position stays as it is.
#[test]
fn a_priced_reversal_without_the_money_is_not_placed() {
    let b = play(Conf { margin: [100.0; 2], ..conf() }, &[FLAT10, FLAT10, [10.0, 10.0, 8.0, 8.0]], |k, b| match k { 0 => long(b), 1 => b.entry("S", false, 500.0, N, 9.0, "", 0.0), _ => {} });
    assert_eq!((trades(&b), b.size()), (vec![], 1.0));
}

/// Large amounts of a cheap coin: the rounding error of the quantity grows with it and must not leave one lot behind (found 2026-12-31: 485.90801877 → 485.90801876 = "closes only a part").
#[test]
fn an_exit_for_everything_leaves_nothing_whatever_the_quantity() {
    let mut x = 48_590_801_877u64;
    for _ in 0..2_000 {
        let q = x as f64 * 1e-8;
        let c = Conf { capital: 1e9, lot: 1e-8, ..conf() };
        let go = |pct: f64| { let mut lines = None; let b = play(c.clone(), &[FLAT10, FLAT10, [10.0, 10.0, 8.0, 9.0]], |k, b| { if k == 0 { b.entry("L", true, q, N, N, "", 0.0); b.exit("X", "L", N, pct, [N, N, N, 9.5], FLAT) } if k == 1 { lines = Some(b.guard_lines().map(|l| l.1)) } }); (lines, b.open.len(), b.closed.len()) };
        assert_eq!(go(N), (Some(Ok(9.5)), 0, 1), "{q}");
        assert_eq!(go(50.0), (Some(Err(at_pine::broker::PART)), 1, 1), "half of {q}");
        x = (x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407)) % 1_000_000_000_000 + 2;
    }
}

/// A line on the tick grid is that very price: a bar whose high or low is exactly the line fills it (102.1 came out as 102.10000000000001, and the stop was missed).
#[test]
fn a_line_touched_exactly_is_filled() {
    for (tick, unit) in [(0.01, 100.0), (0.05, 20.0), (0.0001, 10000.0)] {
        for n in 1001..6000 {
            let line = f64::from(n) / unit;      // the price as a file holds it
            let (flat, hit) = ([line - 9.0 * tick; 4], [line - 9.0 * tick, line, line - 9.0 * tick, line - 9.0 * tick]);
            let b = play(Conf { tick, ..conf() }, &[flat, hit, flat], |k, b| if k == 0 { b.entry("S", false, N, line, N, "", 0.0) });
            assert_eq!(b.closed.len() + b.open.len(), 1, "a limit to sell at {line}");
        }
    }
    // The stop comes on its bar and does not turn into the take-profit of the next one
    let bars = [[100.0; 4], [100.0, 100.5, 99.5, 100.0], [100.0, 102.1, 99.9, 100.5], [100.5, 100.6, 96.0, 96.5]];
    let b = play(conf(), &bars, |k, b| if k == 0 { b.entry("S", false, N, N, N, "", 0.0); b.exit("X", "S", N, N, [N, 96.66, N, 102.1], FLAT) });
    assert_eq!(trades(&b), [(-1.0, 1.0, 1.0, 100.0, 2.0, 102.1)]);
}

/// Coins that cost next to nothing are held by the million, and there the last digit of a number is worth about a lot. Whichever way all of it is closed, nothing is left and the next entry is a new position (found 2027-01-02: 34097226.62341789 left 1e-8 behind and years of trades became one).
#[test]
fn closing_everything_leaves_nothing_of_a_coin_held_by_the_million() {
    let mut x = 3_409_722_662_341_789u64;
    for i in 0..4_000 {
        let q = x as f64 * 1e-8 * 10f64.powi(i % 5);      // 1e5 to 1e12 coins
        let p = 1000.0 / q;
        let c = |margin: f64| Conf { capital: 1001.0, lot: 1e-8, tick: p / 1e6, margin: [margin; 2], ..conf() };
        let bars = [[p; 4]; 5];
        for (way, any) in [("close", false), ("close", true), ("all", false), ("exit", false), ("turn", false)] {
            let b = play(Conf { any, ..c(0.0) }, &bars, |k, b| match (k, way) {
                (0, _) => b.entry("L", true, q, N, N, "", 0.0),
                (1, "close") => b.close("L", N, N, false, 0), (1, "all") => b.close_all(false, 0), (1, "exit") => b.exit("X", "L", N, N, [N, p * 0.5, N, N], FLAT), (1, "turn") => b.entry("S", false, q, N, N, "", 0.0),
                (3, "turn") => b.entry("L", true, q, N, N, "", 0.0), (3, _) => b.close("L", N, N, false, 0), (2, _) => b.entry("L", true, q, N, N, "", 0.0), _ => {}
            });
            let n = |p: u64| b.closed.iter().chain(&b.open).filter(|t| t.pos == p).count();
            assert!((1..=3).all(|p| n(p) <= 1) && n(1) == 1 && n(2) == 1, "{way} {any} {q}: {:?}", b.closed.iter().chain(&b.open).map(|t| (t.pos, t.qty)).collect::<Vec<_>>());
        }
        x = (x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407)) % 10_000_000_000_000_000 + 10_000_000_000_000;
    }
}
