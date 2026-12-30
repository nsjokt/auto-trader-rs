//! What the paper engine asks a script (at_pine::play::Seat): the position after the next open, its price lines, and what it cannot do. Answers worked out by hand; a kept script must equal one run from the first bar.
#[path = "gen/higher.rs"]
mod higher;
use at_pine::broker::{Broker, Conf, Fee, Size};
use at_pine::play::{Make, Seat, Span};
use at_pine::plugins::{unfit, Pick};
use at_pine::rt::{Feed, Script, Sym, S};
use at_pine::Bar;
use std::rc::Rc;

const N: f64 = f64::NAN;
const H: f64 = 3_600_000.0;
fn conf() -> Conf { Conf { capital: 1000.0, size: Size::Fixed, qty: 1.0, pyramid: 0.0, fee: Fee::Percent, fee_value: 0.0, slip: 0.0, on_close: false, margin: [0.0; 2], any: false, v6: true, tick: 0.01, lot: 1e-8, point: 1.0 } }
/// A script written by hand: plots = [close], orders by bar number.
struct Hand { b: Broker, n: f64, f: fn(usize, &mut Broker) }
impl Script for Hand {
    fn plots(&self) -> &'static [S] { &["close"] }
    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) { self.b.on_bar(b, self.n); (self.f)(self.n as usize, &mut self.b); self.b.after(); self.n += 1.0; out.push(b.c) }
    fn broker(&self) -> &Broker { &self.b }
}
macro_rules! hand { ($conf:expr, $f:expr) => { (|_, _, _| Box::new(Hand { b: Broker::new($conf), n: 0.0, f: $f })) as Make } }
fn long(b: &mut Broker) { b.entry("L", true, N, N, N, "", 0.0) }
fn short(b: &mut Broker) { b.entry("S", false, N, N, N, "", 0.0) }
fn bars(x: &[[f64; 4]]) -> Vec<Bar> { x.iter().enumerate().map(|(i, x)| Bar { t: i as f64 * H, o: x[0], h: x[1], l: x[2], c: x[3], v: 1.0 }).collect() }
fn walk(n: usize) -> Vec<Bar> {
    let mut p = 100.0;
    (0..n).map(|k| { let c = p + ((k * 37 % 23) as f64 - 11.0) / 4.0; let b = Bar { t: k as f64 * H, o: p, h: p.max(c) + 0.5, l: p.min(c) - 0.5, c, v: 1.0 }; p = c; b }).collect()
}
/// (side, opened) after every bar, the next open being the last close.
fn wants(make: Make, pick: Option<Pick>, b: &[Bar]) -> Vec<(i8, bool)> { let mut s = Seat::new(make, 3600.0, pick); (1..=b.len()).map(|n| { s.see(&b[..n]).unwrap(); let w = s.want(b[n - 1].c).unwrap(); (w.side, w.opened) }).collect() }

#[test]
fn an_order_is_seen_one_bar_before_it_fills() {
    let b = bars(&[[10.0; 4]; 7]);
    let m = hand!(conf(), |k, b| match k { 1 => long(b), 3 => b.close("L", N, N, false, 0), 4 => short(b), 5 => long(b), _ => {} });
    assert_eq!(wants(m, None, &b), [(0, false), (1, true), (1, false), (0, false), (-1, true), (1, true), (1, false)]);
    // orders that fill at the close of the same bar: the engine acts at the open that follows it
    let m = hand!(Conf { on_close: true, ..conf() }, |k, b| match k { 1 => long(b), 3 => b.close("L", N, N, false, 0), _ => {} });
    assert_eq!(wants(m, None, &b), [(0, false), (1, true), (1, false), (0, false), (0, false), (0, false), (0, false)]);
    let mut s = Seat::new(m, 3600.0, None);
    s.see(&b).unwrap();
    assert_eq!(s.spans(), [Span { side: 1, from: 2, to: Some(4), inside: false }]);
    // an indicator(): in once while its condition holds, out after `hold` bars and in again at that open
    let p = Pick { long: "close>5".into(), hold: 3, ..Default::default() };
    assert_eq!(wants(hand!(conf(), |_, _| {}), Some(p), &b), [(1, true), (1, false), (1, false), (1, true), (1, false), (1, false), (1, true)]);
}

#[test]
fn price_lines_of_the_whole_position_come_with_it() {
    let b = bars(&[[10.0; 4], [10.0, 11.0, 9.5, 10.0], [10.0, 12.0, 9.5, 10.0], [10.0, 10.0, 7.0, 8.0], [8.0; 4]]);
    // 100 ticks below and 200 above the entry, placed with the entry
    let m = hand!(conf(), |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [200.0, N, 100.0, N], [N; 3]) });
    let mut s = Seat::new(m, 3600.0, None);
    s.see(&b[..1]).unwrap();
    let w = s.want(20.0).unwrap();
    assert_eq!((w.side, w.opened, w.limit, w.stop), (1, true, 22.0, 19.0));      // counted from the price it would be filled at
    s.see(&b[..2]).unwrap();
    let w = s.want(10.0).unwrap();
    assert_eq!((w.side, w.opened, w.limit, w.stop), (1, false, 12.0, 9.0));
    s.see(&b).unwrap();
    assert_eq!(s.want(8.0).unwrap().side, 0);
    assert_eq!(s.spans(), [Span { side: 1, from: 1, to: Some(2), inside: true }]);
    // a stop the next open is already past closes there: nothing to hold
    let m = hand!(conf(), |k, b| { if k == 0 { long(b) } if k == 1 { b.exit("X", "L", N, N, [N, N, N, 10.5], [N; 3]) } });
    assert_eq!(wants(m, None, &b[..2]), [(1, true), (0, false)]);
    // no line at all
    let w = { let mut s = Seat::new(hand!(conf(), |k, b| if k == 0 { long(b) }), 3600.0, None); s.see(&b[..1]).unwrap(); s.want(10.0).unwrap() };
    assert!(w.limit.is_nan() && w.stop.is_nan() && w.side == 1);
}

#[test]
fn what_the_engine_cannot_do_is_an_error_with_its_bar() {
    let b = bars(&[[10.0, 11.0, 9.0, 10.0]; 6]);
    let cases: Vec<(&str, usize, Make)> = vec![
        ("buys more", 3, hand!(Conf { pyramid: 3.0, ..conf() }, |k, b| match k { 0 => long(b), 1 => b.entry("M", true, N, N, N, "", 0.0), _ => {} })),
        ("only a part", 3, hand!(conf(), |k, b| match k { 0 => long(b), 1 => b.close("L", N, 50.0, false, 0), _ => {} })),
        ("only a part", 0, hand!(conf(), |k, b| if k == 0 { long(b); b.exit("X", "L", N, 50.0, [N, N, 100.0, N], [N; 3]) })),
        ("trails", 0, hand!(conf(), |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [N; 4], [N, 500.0, 100.0]) })),
        ("at a limit or stop price", 2, hand!(conf(), |k, b| if k == 0 { b.entry("L", true, N, N, 10.5, "", 0.0) })),
        ("by force", 3, hand!(Conf { margin: [100.0; 2], qty: 100.0, fee_value: 1.0, ..conf() }, |k, b| if k == 1 { short(b) })),
    ];
    for (i, (why, bar, m)) in cases.into_iter().enumerate() {
        let mut s = Seat::new(m, 3600.0, None);
        let (n, e) = (1..=b.len()).find_map(|n| { s.see(&b[..n]).unwrap(); Some((n, s.want(10.0).err()?)) }).unwrap_or_else(|| panic!("{i}: {why} not refused"));
        assert!(e.contains(why) && (bar == 0 && n == 1 || e.contains(&format!("bar {bar}: "))), "{i}: {e}");
    }
}

/// The same answers whether the script is kept or started again at every bar — the orders script and one that asks for longer bars.
#[test]
fn a_kept_script_equals_one_run_from_the_first_bar() {
    let b = walk(400);
    fn hi(s: Sym, t: &str, f: Rc<dyn Feed>) -> Box<dyn Script> { Box::new(higher::Pine::new(s, t, f, higher::Inputs::default())) }
    let names = { let mut s = Seat::new(hi, 3600.0, Some(Pick::default())); s.see(&b).unwrap(); s.plots() };
    let mut turns = 0;
    for n in names {
        let p = Pick { long: format!("{n}>100"), short: format!("{n}<98"), hold: 9, ..Default::default() };
        let mut kept = Seat::new(hi, 3600.0, Some(p.clone()));
        for k in 1..=b.len() {
            kept.see(&b[..k]).unwrap();
            if k % 7 != 0 && k < 380 { continue }
            let mut fresh = Seat::new(hi, 3600.0, Some(p.clone()));
            fresh.see(&b[..k]).unwrap();
            assert_eq!(format!("{:?} {:?}", kept.want(b[k - 1].c), kept.spans()), format!("{:?} {:?}", fresh.want(b[k - 1].c), fresh.spans()), "{n} {k}");
        }
        turns += kept.spans().len();
    }
    assert!(turns > 50, "{turns}");
}

/// What it would hold after the next open is what it does hold after that open.
#[test]
fn the_answer_comes_true() {
    let b = walk(300);
    let m = hand!(conf(), |k, b| { match k % 11 { 0 => long(b), 6 => b.close("L", N, N, false, 0), 8 => short(b), _ => {} } if k % 11 == 1 { b.exit("X", "L", N, N, [N, N, 300.0, N], [N; 3]) } });
    let w = wants(m, None, &b);
    let mut s = Seat::new(m, 3600.0, None);
    s.see(&b).unwrap();
    let spans = s.spans();
    assert!(spans.len() > 40 && spans.iter().any(|x| x.inside), "{}", spans.len());
    for k in 0..b.len() - 1 {
        let at = spans.iter().rev().find(|x| x.from <= k + 1 && x.to.is_none_or(|t| t > k + 1 || t == k + 1 && x.inside));
        assert_eq!(w[k].0, at.map_or(0, |x| x.side), "{k}");
        assert_eq!(w[k].1, at.is_some_and(|x| x.from == k + 1), "{k}");
    }
}

#[test]
fn bars_that_changed_or_are_odd_are_never_run_on() {
    let b = walk(60);
    let m = hand!(conf(), |k, b| if k == 3 { long(b) });
    let mut s = Seat::new(m, 3600.0, None);
    s.see(&b).unwrap();
    assert_eq!(s.spans()[0].from, 4);
    s.see(&b[2..]).unwrap();                                    // another first bar: from the start again
    assert_eq!((s.spans()[0].from, s.want(100.0).unwrap().side), (4, 1));
    let mut odd = b.clone();
    odd.push(Bar { c: N, t: 60.0 * H, ..b[59] });
    assert!(s.see(&odd).unwrap_err().contains("not a number"));
    let mut back = b.clone();
    back.push(Bar { t: 0.0, ..b[59] });
    s.see(&b).unwrap();
    assert!(s.see(&back).unwrap_err().contains("not in order"));
    assert!(s.want(N).is_ok_and(|w| w.side == 0));              // nothing was run: nothing to hold
    s.see(&b).unwrap();
    for p in [N, 0.0, -1.0, f64::INFINITY] { assert!(s.want(p).is_err(), "{p}") }
    // one corrected bar in the middle, as many bars or more: the entry of bar 4 has another price, so its stop too
    let mut s = Seat::new(hand!(conf(), |k, b| if k == 3 { long(b); b.exit("X", "L", N, N, [N, N, 9000.0, N], [N; 3]) }), 3600.0, None);
    s.see(&b[..50]).unwrap();
    let old = s.want(100.0).unwrap().stop;
    let mut fixed = b.clone();
    (fixed[4].o, fixed[4].h) = (b[4].o + 7.0, b[4].h + 9.0);
    for n in [50, 60] { s.see(&fixed[..n]).unwrap(); assert_eq!(s.want(100.0).unwrap().stop, old + 7.0) }
    // a finer price step shows up later: the script is made again with it
    fn ticks(s: Sym, _: &str, _: Rc<dyn Feed>) -> Box<dyn Script> { Box::new(Hand { b: Broker::new(Conf { tick: s.mintick, ..conf() }), n: 0.0, f: |k, b| if k == 0 { long(b); b.exit("X", "L", N, N, [N, N, 60.0, N], [N; 3]) } }) }
    let mut b = bars(&[[10.0, 10.5, 9.5, 10.0]; 4]);
    let mut s = Seat::new(ticks, 3600.0, None);
    s.see(&b[..3]).unwrap();
    assert_eq!(s.want(10.0).unwrap().stop, 4.0);                // 60 steps of 0.1 below 10
    b[3].h = 10.25;
    s.see(&b).unwrap();
    assert_eq!(s.want(10.0).unwrap().stop, 9.4);
    let b = walk(60);
    // another symbol than its own: an error, never this coin's bars
    fn other(_: Sym, _: &str, f: Rc<dyn Feed>) -> Box<dyn Script> { f.bars("LAB:OTHER", "60").unwrap(); Box::new(Hand { b: Broker::new(conf()), n: 0.0, f: |_, _| {} }) }
    assert!(Seat::new(other, 3600.0, None).see(&b).unwrap_err().contains("another symbol"));
    // a script that stops says so, every time
    let mut s = Seat::new(hand!(conf(), |k, _| assert!(k < 20, "over")), 3600.0, None);
    s.see(&b[..20]).unwrap();
    for _ in 0..2 { let e = s.see(&b).unwrap_err(); assert!(e.contains("stopped at bar 20") && e.contains("over"), "{e}") }
}

/// The text alone: what is called, whether or not it ever ran.
#[test]
fn calls_the_engine_cannot_do_are_found_in_the_text() {
    let of = |body: &str| unfit(&at_pine::convert::convert(&format!("//@version=6\n{body}\n"), "").unwrap_or_else(|e| panic!("{body}: {e:?}")).code);
    let s = "strategy('t')\n";
    for ok in ["strategy.entry('a,(', strategy.long, qty = 3)\nstrategy.exit('x', 'a,(', stop = low, limit = math.max(high, 1))\nstrategy.close('a,(')\nstrategy.close_all()", "strategy.exit('x', qty_percent = 100, loss = 10)"] { assert_eq!(of(&format!("{s}{ok}")), [""; 0], "{ok}") }
    for (body, why) in [("strategy.entry('L', strategy.long, stop = high)", "strategy.entry"), ("strategy.entry('L', strategy.long, limit = low)", "strategy.entry"), ("strategy.order('L', strategy.long)", "strategy.order"),
                        ("strategy.close('L', qty = 1)", "strategy.close"), ("strategy.close('L', qty_percent = 50)", "strategy.close"), ("strategy.exit('x', qty = 1, loss = 5)", "strategy.exit with qty"),
                        ("strategy.exit('x', qty_percent = 30, loss = 5)", "strategy.exit with qty"), ("strategy.exit('x', trail_points = 5, trail_offset = 2)", "trail_price"), ("strategy.exit('x', trail_price = high, trail_offset = 2)", "trail_price")] {
        let l = of(&format!("{s}{body}"));
        assert!(l.len() == 1 && l[0].contains(why), "{body}: {l:?}");
    }
    assert!(of("strategy('t', pyramiding = 2)\nstrategy.entry('L', strategy.long)")[0].contains("pyramiding"));
    assert_eq!(of("strategy('t', pyramiding = 1)\nstrategy.entry('L', strategy.long)"), [""; 0]);
    assert_eq!(of("indicator('t')\nplot(close)"), [""; 0]);
}
