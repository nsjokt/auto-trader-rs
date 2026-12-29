//! 모의 체결기 — 정답 = 손 계산(규칙은 TradingView 도움말·결과에서). 실제 전략의 순이익 대조는 at-lab pine-survey --gt.
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::Bar;

const N: f64 = f64::NAN;
const NO: [f64; 4] = [N; 4];
const FLAT: [f64; 3] = [N; 3];
fn conf() -> Conf { Conf { capital: 1000.0, size: Size::Fixed, qty: 1.0, pyramid: 1.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0; 2], any: false, v6: true, tick: 0.01, lot: 0.001, point: 1.0 } }
/// 봉 [시·고·저·종] 을 돌리며 봉마다 script(봉 번호).
fn play(c: Conf, bars: &[[f64; 4]], mut script: impl FnMut(usize, &mut Broker)) -> Broker {
    let mut b = Broker::new(c);
    for (k, x) in bars.iter().enumerate() { b.on_bar(Bar { t: k as f64, o: x[0], h: x[1], l: x[2], c: x[3], v: 1.0 }, k as f64); script(k, &mut b); b.after() }
    b
}
/// 닫힌 거래 (방향, 양, 진입 봉, 진입가, 청산 봉, 청산가).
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

/// 시가에 가까운 극값이 먼저다.
#[test]
fn inside_a_bar_the_nearer_extreme_comes_first() {
    let go = |bar: [f64; 4]| trades(&play(conf(), &[FLAT10, [11.0; 4], bar], |k, b| { if k == 0 { long(b) } if k == 1 { b.exit("X", "L", N, N, [N, 13.0, N, 10.0], FLAT) } }))[0].5;
    assert_eq!(go([12.0, 13.5, 9.0, 10.0]), 13.0);      // 고가까지 1.5 < 저가까지 3
    assert_eq!(go([11.0, 14.0, 9.5, 12.0]), 10.0);      // 저가까지 1.5 < 고가까지 3
    assert_eq!(go([9.0, 14.0, 8.5, 12.0]), 9.0);        // 손절선을 넘어 시작 = 시가
    assert_eq!(go([15.0, 16.0, 9.5, 12.0]), 15.0);      // 지정가를 넘어 시작 = 시가(더 좋은 값)
}

/// 진입한 봉 안에서도 손절이 살아 있다(진입과 함께 건 것).
#[test]
fn an_exit_placed_with_the_entry_works_on_the_entry_bar() {
    let b = play(conf(), &[FLAT10, [10.0, 12.0, 8.0, 11.0], FLAT10], |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [N, N, 100.0, N], FLAT) });
    assert_eq!(trades(&b), [(1.0, 1.0, 1.0, 10.0, 1.0, 9.0)]);      // 손절 100틱 = 1.0
}

#[test]
fn trailing_stop_follows_the_best_price_after_it_is_armed() {
    let bars = [[100.0; 4], [100.0, 104.0, 99.0, 103.0], [101.0, 110.0, 100.0, 104.0]];
    let go = |bars: &[[f64; 4]]| trades(&play(conf(), bars, |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, NO, [N, 500.0, 200.0]) }));
    assert_eq!(go(&bars), [(1.0, 1.0, 1.0, 100.0, 2.0, 108.0)]);     // 105 에서 켜지고 110 까지 따라간 뒤 −2
    assert_eq!(go(&bars[..2]), []);                                   // 104 는 아직 안 켜짐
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
    // 몫은 처음 산 양에서 센다: 50% 둘이면 다 닫힌다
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
    assert_eq!((both(false).open.len(), both(false).avg()), (1, 9.5));      // 하나가 체결되면 같은 묶음은 취소
    assert_eq!((both(true).open.len(), both(true).avg()), (1, 11.0));
}

/// 증거금 100%: 살 돈이 없으면 들어가지 않고, 숏이 크게 밀리면 모자란 양의 네 배를 그 자리에서 닫는다.
#[test]
fn margin_refuses_and_calls() {
    let c = || Conf { margin: [100.0; 2], ..conf() };
    assert_eq!(play(c(), &[FLAT10, FLAT10], |k, b| if k == 0 { b.entry("L", true, 101.0, N, N, "", 0.0) }).size(), 0.0);
    let b = play(c(), &[FLAT10, FLAT10, [10.0, 12.0, 10.0, 11.0]], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0) });
    // 12 에서 자본 1000 − 180 = 820, 필요 1080 → 모자람 260 ÷ 12 = 21.666 → ×4 = 86.664
    assert_eq!((b.margin_calls, trades(&b)), (1, vec![(-1.0, 86.664, 1.0, 10.0, 2.0, 12.0)]));
}

/// 뒤집는 시장가: 낼 때 이미 모자라면 반대쪽만 닫고, 낼 때는 됐는데 채울 값에서 모자라면 통째로 거절한다(반대쪽도 그 청산도 그대로 두되 청산은 다시 낼 때까지 쉰다).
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
    // 100 × 10.5 = 1050 > 1000.5. 고가 10.6 이 목표가 10.4 를 지나도 그 청산은 쉬고 있다. 함께 낸 닫기도 없어진다
    for again in [false, true] { let b = go(100.0, [10.5, 10.6, 10.0, 10.0], again); assert_eq!((trades(&b), b.size()), (vec![], 1.0)); }
    assert_eq!(go(90.0, [10.5; 4], false).size(), -90.0);
}

/// 이름을 적은 청산은 아직 안 채워진 뒤집는 진입에도 걸리고, 안 적은 청산은 지금 포지션에만 걸린다.
#[test]
fn an_exit_named_for_a_pending_reversal_is_live_on_its_bar() {
    let go = |from: &'static str| trades(&play(conf(), &[FLAT10, FLAT10, [10.0, 12.0, 10.0, 11.0]], |k, b| match k { 0 => long(b), 1 => { b.entry("S", false, N, N, N, "", 0.0); b.exit("X", from, N, N, [N, N, N, 11.5], FLAT) } _ => {} }));
    assert_eq!(go("S"), [(1.0, 1.0, 1.0, 10.0, 2.0, 10.0), (-1.0, 1.0, 2.0, 10.0, 2.0, 11.5)]);
    assert_eq!(go("").len(), 1);
}

/// 값을 정한 진입은 낼 때 뒤집을 양을 굳힌다: 그 사이 반대쪽이 닫히면 그만큼 더 연다. 시장가는 채울 때 본다.
#[test]
fn a_priced_reversal_freezes_what_it_has_to_close() {
    let go = |stop: f64| play(conf(), &[FLAT10, FLAT10, [10.0, 11.5, 10.0, 11.0]], |k, b| match k { 0 => b.entry("S", false, N, N, N, "", 0.0), 1 => { b.entry("L", true, N, N, stop, "", 0.0); b.close("S", N, N, false, 0) } _ => {} }).size();
    assert_eq!((go(11.0), go(N)), (2.0, 1.0));
}

/// 앞 주문이 이미 뒤집은 포지션을 뒤의 모두 닫기가 다시 닫지 않는다.
#[test]
fn close_all_placed_before_a_reversal_filled_does_not_close_the_new_side() {
    let b = play(conf(), &[FLAT10; 4], |k, b| match k { 0 => long(b), 1 => { b.entry("S", false, N, N, N, "", 0.0); b.close_all(false, 0) } _ => {} });
    assert_eq!((b.closed.len(), b.size()), (1, -1.0));
}

/// 따라가는 폭은 온 틱으로 버림, 안 적으면 0(켜지는 값에서 바로 닫는다).
#[test]
fn trailing_offset_is_whole_ticks_and_defaults_to_zero() {
    let bars = [[100.0; 4], [100.0, 104.0, 99.0, 103.0], [101.0, 110.0, 100.0, 104.0]];
    let go = |off: f64, stop: f64| trades(&play(conf(), &bars, |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [N, N, N, stop], [N, 500.0, off]) }))[0].5;
    assert_eq!((go(200.9, N), go(N, 50.0)), (108.0, 105.0));
}

/// 들어갈 때 낸 수수료는 그때부터 평가액에서 빠진다: 자본 1000, 90 × 10 의 1% = 9.
#[test]
fn the_entry_fee_is_paid_when_the_trade_opens() {
    let c = Conf { fee_value: 1.0, margin: [100.0; 2], ..conf() };
    let b = play(c.clone(), &[FLAT10, FLAT10], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0) });
    assert_eq!((b.net, b.equity(), b.paid()), (-9.0, 991.0, 9.0));
    assert_eq!(b.profit_open(&b.open[0]), -18.0);      // 지금 닫으면 낼 수수료까지
    // 12 에서 991 − 180 = 811, 필요 1080 → 269 ÷ 12 = 22.416 → ×4 = 89.664
    assert_eq!(trades(&play(c, &[FLAT10, FLAT10, [10.0, 12.0, 10.0, 11.0]], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0) }))[0].1, 89.664);
}

/// 한 봉에 같은 이름을 나눠 닫기: v6 는 적은 자리마다 처음 양의 몫씩, v5 는 마지막 것 하나만(먼저 낸 것이 남길 양까지).
#[test]
fn partial_closes_on_one_bar_stack_in_v6_only() {
    let go = |v6, sites: [usize; 2], q: [f64; 2]| play(Conf { v6, qty: 10.0, ..conf() }, &[FLAT10; 4], |k, b| match k { 0 => long(b), 1 => for i in 0..2 { b.close("L", q[i], N, false, sites[i]) }, _ => {} }).size();
    assert_eq!(go(true, [1, 2], [3.0, 4.0]), 3.0);
    assert_eq!(go(true, [1, 1], [3.0, 4.0]), 6.0);
    assert_eq!(go(false, [1, 2], [3.0, 4.0]), 6.0);
    assert_eq!(go(true, [1, 1], [8.0, 3.0]), 7.0);      // v5 의 남길 양 규칙은 v6 에 없다
    assert_eq!([go(false, [1, 2], [3.0, N]), go(false, [1, 2], [N, 3.0])], [3.0, 0.0]);
}

/// immediately = true: 그 봉 종가에 닫히고, 스크립트가 보는 양은 그 봉이 끝날 때까지 그대로다.
#[test]
fn an_immediate_close_settles_after_the_script() {
    let mut seen = vec![];
    let b = play(conf(), &[FLAT10, FLAT10, [10.0, 12.0, 9.0, 11.0], FLAT10], |k, b| { if k == 0 { long(b) } if k == 2 { b.close("L", N, N, true, 0) } seen.push(b.size()) });
    assert_eq!((seen, b.closed[0].exit, b.closed[0].exit_bar), (vec![0.0, 1.0, 1.0, 0.0], 11.0, 2.0));
}

/// pyramiding 이 세는 것은 남은 진입 몫이지 거래 수가 아니다.
#[test]
fn pyramiding_counts_entries_that_still_have_a_share() {
    // A 2 + B 1 에서 B 를 닫으면 FIFO 로 A 의 1 이 닫혀 거래는 여전히 둘이지만 남은 몫은 A 하나 → 하나 더 들어간다
    let go = |second: &'static str| play(Conf { pyramid: 2.0, ..conf() }, &[FLAT10; 5], |k, b| match k {
        0 => { b.entry("A", true, 2.0, N, N, "", 0.0); b.entry("B", true, 1.0, N, N, "", 0.0) }
        1 => b.close(second, 1.0, N, false, 0),
        2 => b.entry("C", true, 5.0, N, N, "", 0.0),
        _ => {}
    }).size();
    assert_eq!((go("B"), go("A")), (7.0, 2.0));
}

/// 취소한 청산을 다시 내면 따라가는 손절은 처음부터 다시 켜진다.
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

/// 봉마다 켜지는 값을 새로 계산해 다시 낸 따라가는 손절은 앞 봉의 고가를 잊고 낸 봉의 종가에서 다시 시작한다. 폭만 바꾸면 고가는 이어진다.
#[test]
fn a_moved_activation_restarts_the_trail_from_the_close() {
    let bars = [FLAT10, [10.0, 14.0, 10.0, 13.8], [13.8, 13.8, 13.0, 13.0]];
    let go = |points: [f64; 2], off: [f64; 2]| trades(&play(conf(), &bars, |k, b| { if k == 0 { long(b) } if k < 2 { b.exit("X", "L", N, N, NO, [N, points[k], off[k]]) } })).last().map(|t| t.5);
    assert_eq!([go([100.0, 100.0], [50.0, 50.0]), go([100.0, 101.0], [50.0, 50.0]), go([100.0, 100.0], [50.0, 70.0])], [Some(13.5), Some(13.3), Some(13.3)]);
    // 낸 봉의 종가가 켜지는 값에 못 미치면 다음 봉에서 닿을 때 켜진다
    assert_eq!(go([100.0, 390.0], [50.0, 50.0]), None);
}

/// 고가가 곧 종가인 봉에서도 숏의 증거금은 고가에 닿을 때 본다 — 목표가보다 먼저.
#[test]
fn the_margin_is_checked_at_a_high_that_is_also_the_close() {
    let b = play(Conf { margin: [100.0; 2], ..conf() }, &[FLAT10, [10.0, 10.5, 8.0, 10.5]], |k, b| if k == 0 { b.entry("S", false, 100.0, N, N, "", 0.0); b.exit("X", "S", N, N, [N, 9.0, N, N], FLAT) });
    // 10.5 에서 자본 950, 필요 1050 → 100 ÷ 10.5 = 9.523 → ×4 = 38.092
    assert_eq!(trades(&b), [(-1.0, 38.092, 1.0, 10.0, 1.0, 10.5), (-1.0, 61.908, 1.0, 10.0, 1.0, 9.0)]);
}

/// 새 진입이 더하기인지 뒤집기인지는 이미 낸 시장가가 채워진 뒤의 포지션으로 본다: 닫기를 먼저 냈으면 같은 쪽 손절 진입도 자리가 있다.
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
    // 시장가 뒤집기를 먼저 냈으면 손절 진입은 새 쪽을 다시 뒤집는다
    let b = play(conf(), &bars, |k, b| match k { 0 => b.entry("S", false, N, N, N, "", 0.0), 1 => { b.entry("L", true, 2.0, N, N, "", 0.0); b.entry("T", false, 1.0, N, 9.5, "", 0.0) } _ => {} });
    assert_eq!((trades(&b), b.size()), (vec![(-1.0, 1.0, 1.0, 10.0, 2.0, 10.0), (1.0, 2.0, 2.0, 10.0, 2.0, 9.5)], -1.0));
}

/// 값과 틱을 함께 적으면 v5 는 값만, v6 는 먼저 닿는 쪽.
#[test]
fn a_price_and_ticks_together() {
    let go = |v6| trades(&play(Conf { v6, ..conf() }, &[FLAT10, FLAT10, [10.0, 11.0, 10.0, 11.0]], |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [50.0, 12.0, N, N], FLAT) }));
    assert_eq!((go(false), go(true)), (vec![], vec![(1.0, 1.0, 1.0, 10.0, 2.0, 10.5)]));
}

/// 시가가 손절을 건너뛰면 증거금보다 손절이 먼저다: 전부 손절로 닫히고 마진콜은 없다.
#[test]
fn a_gap_through_the_stop_beats_the_margin_call() {
    let b = play(Conf { margin: [100.0; 2], ..conf() }, &[FLAT10, FLAT10, [12.0; 4]], |k, b| if k == 0 { b.entry("S", false, 90.0, N, N, "", 0.0); b.exit("X", "S", N, N, [N, N, N, 11.0], FLAT) });
    assert_eq!((b.margin_calls, trades(&b)), (0, vec![(-1.0, 90.0, 1.0, 10.0, 2.0, 12.0)]));
}

/// 값을 적은 반대 진입도 돈이 모자라면 아예 안 걸린다 — 앞 포지션이 그대로 남는다.
#[test]
fn a_priced_reversal_without_the_money_is_not_placed() {
    let b = play(Conf { margin: [100.0; 2], ..conf() }, &[FLAT10, FLAT10, [10.0, 10.0, 8.0, 8.0]], |k, b| match k { 0 => long(b), 1 => b.entry("S", false, 500.0, N, 9.0, "", 0.0), _ => {} });
    assert_eq!((trades(&b), b.size()), (vec![], 1.0));
}
