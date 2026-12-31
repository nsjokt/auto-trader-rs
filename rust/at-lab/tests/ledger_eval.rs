//! Ledger verdicts (M104.5) — compared with the numbers the old Python evaluator gave for the same made-up ledgers (tests/data/ledger_eval_gold.json, made on 12-27 from the archive branch archive/python-20261226).
//! For comparing real ledgers there is the ignored test at the very bottom (only the caller reads the values).
use at_data::venue::us as cal;
use at_jobs::ledger::book::{bar_j, lines, tail_hash, Txn};
use at_jobs::ledger::collect::COINS;
use at_jobs::ledger::js::{self, J};
use at_jobs::ledger::{judge, run_cycle, us as us_book, World};
use at_jobs::{obj, Res};
use at_lab::ledger::replay::{self, Blocked, Market};
use at_lab::ledger::*;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::process::Command;

const M: i64 = 60_000;
const H4: i64 = 240 * M;
const T0: i64 = 1_798_300_920_000;      // 2026-12-26T16:02 UTC, first cycle of the new clock
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_eval_{name}_{}", std::process::id()));
    if d.exists() { std::fs::remove_dir_all(&d).unwrap() }
    std::fs::create_dir_all(&d).unwrap();
    d
}

// ── made-up data: the same formulas as on the Python side ──
fn tri(m: i64, p: i64) -> f64 { (m % (2 * p) - p).abs() as f64 / p as f64 }
fn price(c: usize, t: i64) -> f64 { let (m, k) = (t / M, 7 + 4 * c as i64); 100.0 + 6.0 * tri(m, 1733 + 100 * k) + 3.0 * tri(m, 311 + 10 * k) + (m * k % 97) as f64 / 200.0 }
fn bar(p: f64, q: f64, w: f64) -> [f64; 5] { [p, p.max(q) + w, p.min(q) - w, q, 1.0] }
fn market(a: i64, b: i64) -> Market {
    let fund: Vec<(i64, f64)> = (a / 28_800_000 + 1..=b / 28_800_000).map(|k| (k * 28_800_000, 0.0001 * (k % 3 - 1) as f64)).collect();
    Market { bars: COINS.iter().enumerate().map(|(i, c)| (c.to_string(), (a..b).step_by(M as usize).map(|t| (t, bar(price(i, t), price(i, t + M), 0.05))).collect())).collect(), funding: COINS.iter().map(|c| (c.to_string(), fund.clone())).collect() }
}
fn uprice(i: usize, d: i64) -> f64 { (50 + 10 * i) as f64 * (1.0 + 0.12 * tri(d, 11 + i as i64 % 5)) + (d * (i as i64 + 3) % 41) as f64 / 40.0 }
fn umarket(a: i64, b: i64) -> Market { Market { bars: us_book::SYMBOLS.iter().enumerate().map(|(i, s)| (s.to_string(), (a..=b).filter(|d| cal::is_trading_day(*d)).map(|d| (d * DAY, bar(uprice(i, d), uprice(i, d + 1), 0.3))).collect())).collect(), funding: vec![] } }
fn mix(i: usize, c: usize, salt: u64) -> u64 { let h = ((i as u64 * 2_654_435_761 + c as u64 * 40_503 + salt * 97) as u32) as u64; let h = ((h ^ h >> 15) * 2_246_822_519) as u32 as u64; h ^ h >> 13 }
fn dec(i: usize, c: usize, salt: u64) -> J {
    let h = mix(i, c, salt);
    if (h >> 20) % 23 == 0 { return J::Null }
    let d = ["long", "long", "short", "short", "flat"][(h % 5) as usize];
    obj! {"direction" => d, "mode" => if d == "flat" { "flat" } else { ["revert", "trend"][((h >> 8) % 2) as usize] }, "confidence" => 1 + ((h >> 16) % 5) as i64, "reason" => ""}
}
fn rows(names: &[&str], cycles: &[String], salt: u64) -> Vec<J> {
    cycles.iter().enumerate().map(|(i, c)| {
        let st = if i % 37 == 5 { "missed" } else if i % 41 == 7 { "failed" } else { "ok" };
        let r = obj! {"cycle" => c.as_str(), "status" => st, "llm" => if mix(i, 0, 50 + salt) % 9 != 0 { "claude-opus-5-6" } else { "claude-sonnet-5-5" }};
        let r = if c.len() == 10 { r.with("for", cal::iso((day(c) + 1..).find(|d| cal::is_trading_day(*d)).unwrap())) } else { r };
        if st == "missed" { return r }
        let d = names.iter().enumerate().map(|(k, s)| (s.to_string(), if st == "failed" { J::Null } else { dec(i, k, if mix(i, k, 9) % 3 == 0 { salt } else { 0 }) })).collect();
        r.with("decisions", J::Obj(d)).with("failures", if i % 29 == 3 { obj! {names[0] => "timeout"} } else { obj! {} })
    }).collect()
}
fn snaps(cycles: &[String], salt: u64) -> Vec<J> {
    cycles.iter().enumerate().filter(|(i, _)| i % 37 != 5).map(|(i, c)| obj! {"cycle" => c.as_str(), "snapshot" => obj! {"news" => (0..5).map(|k| obj! {"title" => format!("n{}", (i as u64 * 3 + k * (1 + salt % 2)) % 11)}).collect::<Vec<_>>(),
        "bluesky" => J::Obj(COINS.iter().enumerate().map(|(k, s)| (s.to_string(), obj! {"posts_in_page" => (mix(i, k, 70) % 90) as i64})).collect()),
        "bluesky_meta" => obj! {"delivered" => mix(i, 1, 71) % 10 != 0, "queries" => obj! {"q" => obj! {"saturated" => mix(i, 2, 72) % 2 == 0}}, "dropped_dup" => (i % 4) as i64, "dropped_author_cap" => (i % 3) as i64, "skipped_bad_post" => (i % 2) as i64}}}).collect()
}
fn day(c: &str) -> i64 { cycle_ms(c).unwrap() / DAY }
fn cycles(n: usize) -> Vec<String> { (0..n as i64).map(|k| iso_ms(T0 + k * H4)).collect() }
fn sessions(n: usize) -> Vec<String> { (day("2026-12-28")..).filter(|d| cal::is_trading_day(*d)).take(n).map(cal::iso).collect() }
fn write(root: &Path, files: &[(&str, &[J])]) {
    std::fs::create_dir_all(root).unwrap();
    let mut t = Txn::default();
    for (n, l) in files { for r in *l { t.add(root, n, r.clone()).unwrap() } }
    t.commit(root).unwrap();
}
/// Events written by the live ledger's own runner (run_cycle) when given those decisions.
fn book_of(js: &[J], m: &Market, root: &Path) -> Vec<J> {
    for j in js {
        let (now, n) = (cycle_ms(j.str("cycle").unwrap()).unwrap() * 1000 + 60_000_000, Cell::new(0));
        let d = J::Obj(COINS.iter().map(|c| (c.to_string(), if judged(j) { j.get("decisions").unwrap().get(c).unwrap().clone() } else { J::Null })).collect());
        run_cycle(now, root, &World { clock: &|| { n.set(n.get() + 1); now + 120_000_000 }, sleep: &|_| (), who: None, collect: &|_| Ok(obj! {}), judge: &|_, _| Ok(obj! {"prompt_sha256" => "x", "decisions" => d.clone(), "failures" => obj! {}}),
            bars: &|c, a, b| Ok(m.cut(c, a, b).to_vec()), funding: &|c, a, b| m.rate(c, a, b) }, false).unwrap();
    }
    lines(&root.join("events.jsonl")).unwrap()
}
fn us_book_of(js: &[J], m: &Market, root: &Path) -> Vec<J> {
    for j in js {
        let d = day(j.str("cycle").unwrap());
        let now = (cal::session(d).unwrap().1 + 3_600_000) * 1000;
        let x = J::Obj(us_book::SYMBOLS.iter().map(|c| (c.to_string(), if judged(j) { j.get("decisions").unwrap().get(c).unwrap().clone() } else { J::Null })).collect());
        us_book::run_session(now, root, &us_book::World { clock: &|| now, collect: &|_| Ok(obj! {}), judge: &|_| Ok(obj! {"prompt_sha256" => "x", "decisions" => x.clone(), "failures" => obj! {}}), bars: &|s, a, b| m.cut(s, a * DAY, b * DAY + 1).to_vec() }).unwrap();
    }
    lines(&root.join("events.jsonl")).unwrap()
}
fn bare(e: &J) -> String { let mut e = e.clone(); e.pop("prev"); e.pop("hash"); e.dumps() }
fn exits(ev: &[J]) -> Vec<String> { ev.iter().filter(|e| e.str("type").unwrap() == "exit").map(bare).collect() }

// ── comparing with the answers of the old evaluator ──
/// Old field name → new field. When values differ only the field's name (it is used on real ledgers too, so no values are written).
fn differ(at: &str, old: &J, new: &J, out: &mut Vec<String>) {
    match (old, new) {
        (J::Obj(a), _) => for (k, v) in a { differ(&format!("{at}.{k}"), v, new.get(k).unwrap_or(&J::Str("no field".into())), out) },
        (J::Arr(a), J::Arr(b)) if a.len() == b.len() => for (i, (x, y)) in a.iter().zip(b).enumerate() { differ(&format!("{at}[{i}]"), x, y, out) },
        _ => if !(old == new || old.n().is_some() && old.n() == new.n()) { out.push(at.into()) }
    }
}
fn coin_cells(js: &[J], ev: &[J], m: &Market, days: f64, now: i64) -> J {
    let seq = replay::seq(js).unwrap();
    let s = shift(seq.len(), 6, &|k| replay::coins(&seq, k, m, None)).unwrap();
    obj! {"verdict" => verdict(ev, js, days, &s, false).unwrap(), "stop" => stop_check(js, ev, now, false).unwrap()}
}
fn us_cells(js: &[J], ev: &[J], m: &Market, days: f64, now: i64) -> J {
    let seq = replay::seq(js).unwrap();
    let s = shift(seq.len(), 5, &|k| replay::us(&seq, k, m)).unwrap();
    let stop = stop_check(js, ev, now, true).unwrap();
    let n = stop.get("expected_cycles").unwrap().clone();
    obj! {"verdict" => verdict(ev, js, days, &s, true).unwrap(), "stop" => stop.with("expected_sessions", n)}
}
/// The computations of M65 and M66 laid out in the field layout of the old evaluator.
fn pair_cells(which: &str, l: &Ledger, base: &Ledger, cycles: &[i64], m: &Market) -> J {
    let ((d, _), r) = pair::measure(which, l, base, l.ev.clone(), base.ev.clone(), cycles, m).unwrap();
    let rep = r.get("report_only").unwrap().clone();
    let g = |k: &str| rep.get(k).unwrap().clone();
    let (x, y, same) = (g("variant"), g("m61"), g("same_model"));
    let rate = |e: &J| { let l: Vec<f64> = COINS.iter().map(|c| e.get("coin_fail_rate").unwrap().num(c).unwrap()).collect(); (l.iter().sum::<f64>() / 3.0 * 1e12).round() / 1e12 };
    let sns = |k: &str| rep.get("sns").map_or(J::Null, |s| s.get(k).unwrap().clone());
    let engine = |e: &J| obj! {"models" => e.get("models").unwrap().clone(), "timeouts" => e.int("timeouts").unwrap()};
    let decide = r.clone().with("label", r.str("verdict").unwrap()).with("m65_abs", r.num("own_pnl").unwrap()).with("c3_abs", r.get("c3_own").unwrap().clone());
    let mean = |j: J| { let v = j.get("mean_diff").and_then(J::n).map(|x| (x * 1e15).round() / 1e15); j.with("mean_diff", v) };
    obj! {"d" => d, "decide" => decide, "funding" => vec![g("funding_recheck").get("variant").unwrap().clone(), g("funding_recheck").get("m61").unwrap().clone()], "level" => mean(g("decision_level")), "agree" => g("direction_agreement"),
        "engine" => vec![engine(&x), engine(&y)], "delivered" => sns("delivered_only"), "void" => r.get("sns_void").cloned(), "shift_p" => g("shift_p"), "posts" => sns("posts_per_coin_median"), "prompt_mismatch" => g("prompt_mismatch"),
        "reports" => rep.clone().with("same_model_pairs", same.int("n").unwrap()).with("same_model_sum_d", same.num("sum_d").unwrap()).with("m65", x.clone()).with("m61", y.clone()).with("coin_fail_rate", obj! {"m65" => rate(&x), "m61" => rate(&y)})}
}
/// Aligns only the last digits that cannot be compared: two fields where the old code adds in an order that changes from run to run (a set) or divides at another place. The SNS fields exist only for M66.
fn tidy(mut old: J, which: &str) -> J {
    let r = |j: &J, k: &str, p: f64| J::from((j.num(k).unwrap() * p).round() / p);
    let l = old.get("level").unwrap().clone();
    old.set("level", l.clone().with("mean_diff", r(&l, "mean_diff", 1e15)));
    let mut rep = old.get("reports").unwrap().clone();
    let f = rep.get("coin_fail_rate").unwrap().clone();
    rep.set("coin_fail_rate", obj! {"m65" => r(&f, "m65", 1e12), "m61" => r(&f, "m61", 1e12)});
    old.set("reports", rep);
    if which == "pos" { for k in ["delivered", "void", "posts"] { old.pop(k); } }
    old
}
fn gold() -> J { js::parse(include_str!("data/ledger_eval_gold.json")).unwrap() }

#[test]
fn coin_numbers_are_the_old_evaluators() {
    let (g, d, c) = (gold(), dir("coin"), cycles(90));
    let m = market(T0, T0 + 89 * H4 + 5 * M);
    let ms: Vec<i64> = c.iter().map(|x| cycle_ms(x).unwrap()).collect();
    let l: Vec<Ledger> = ["live_judge", "live_judge_pos", "live_judge_sns"].iter().enumerate().map(|(i, n)| {
        let js = rows(&COINS, &c, i as u64);
        let ev = book_of(&js, &m, &d.join("run").join(n));
        write(&d.join(n), &[("judgments.jsonl", &js), ("events.jsonl", &ev.iter().map(|e| js::parse(&bare(e)).unwrap()).collect::<Vec<_>>()), ("snapshots.jsonl", &snaps(&c, i as u64))]);
        // The replay that writes no files gives the same exits as the live ledger, to the letter
        assert_eq!(replay::coins(&replay::seq(&js).unwrap(), 0, &m, None).unwrap().iter().map(bare).collect::<Vec<_>>(), exits(&ev), "{n}");
        Ledger::read(d.join(n)).unwrap()
    }).collect();
    let mut bad = vec![];
    let want: Vec<J> = l[0].ev.iter().filter(|e| e.str("type").unwrap() == "exit").map(|e| J::Arr(["trade_id", "exit_ms", "reason", "pnl_usd", "flip_pnl_usd"].iter().map(|k| e.get(k).unwrap().clone()).collect())).collect();
    differ("exits", g.get("exits").unwrap(), &J::Arr(want), &mut bad);
    differ("coin", g.get("coin").unwrap(), &coin_cells(&l[0].js, &l[0].ev, &m, 89.0 / 6.0, T0 + 89 * H4 + 90 * M), &mut bad);
    // Made-up snapshots lack the fields for a prompt — lines without a hash are not compared
    for (i, w) in [(1, "pos"), (2, "sns")] { differ(w, &tidy(g.get(w).unwrap().clone(), w), &pair_cells(w, &l[i], &l[0], &ms, &m), &mut bad) }
    assert!(bad.is_empty(), "{bad:?}");
    std::fs::remove_dir_all(d).unwrap();
}
#[test]
fn us_numbers_are_the_old_evaluators() {
    let (g, d, c) = (gold(), dir("us"), sessions(60));
    let (a, b) = (day(&c[0]), day(&c[59]));
    let (m, js) = (umarket(a, b), rows(&us_book::SYMBOLS, &c, 0));
    let ev = us_book_of(&js, &m, &d);
    let seq = replay::seq(&js).unwrap();
    assert_eq!(replay::us(&seq, 0, &m).unwrap().iter().map(bare).collect::<Vec<_>>(), exits(&ev));
    // When a cycle is missing for a day the decision before it is dropped · on a day without a bar that symbol is left as it is
    let mut gap = js.clone();
    gap.remove(9);
    let mut hole = umarket(a, b);
    hole.bars[4].1.remove(20);
    assert_eq!(replay::us(&replay::seq(&gap).unwrap(), 0, &hole).unwrap().iter().map(bare).collect::<Vec<_>>(), exits(&us_book_of(&gap, &hole, &d.join("gap"))));
    let mut bad = vec![];
    let want: Vec<J> = ev.iter().filter(|e| e.str("type").unwrap() == "exit").map(|e| J::Arr(["trade_id", "exit_ms", "reason", "pnl_usd", "flip_pnl_usd"].iter().map(|k| e.get(k).unwrap().clone()).collect())).collect();
    differ("us_exits", g.get("us_exits").unwrap(), &J::Arr(want), &mut bad);
    differ("us", g.get("us").unwrap(), &us_cells(&js, &ev, &m, (b - a) as f64, (b + 1) * DAY), &mut bad);
    assert!(bad.is_empty(), "{bad:?}");
    std::fs::remove_dir_all(d).unwrap();
}

// ── the rules one by one ──
#[test]
fn numpy_numbers() {
    let mut r = np::Rng::new(61);
    assert_eq!((0..20).map(|_| r.below(2)).collect::<Vec<_>>(), [0, 0, 1, 1, 0, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 1, 1, 0, 0, 1]);
    let mut r = np::Rng::new(66);
    assert_eq!((0..26).map(|_| r.below(13)).collect::<Vec<_>>(), [12, 12, 3, 9, 8, 0, 9, 8, 10, 6, 11, 11, 8, 1, 10, 5, 11, 5, 6, 11, 12, 10, 3, 6, 2, 1]);
    let (mut r, v) = (np::Rng::new(62), (0..20).map(|x| x as f64).collect::<Vec<_>>());
    assert_eq!(r.shuffled(&v), [19., 14., 15., 0., 4., 16., 2., 1., 3., 7., 11., 12., 6., 8., 17., 9., 18., 5., 13., 10.]);
    assert_eq!(r.shuffled(&v[..7]), [0., 5., 3., 1., 4., 2., 6.]);
    // The known first numbers of SplitMix64 (state 1234567)
    let mut s = np::SplitMix64(1_234_567);
    assert_eq!([s.next(), s.next()], [6_457_827_717_110_365_317, 3_203_168_211_198_807_973]);
    assert_eq!((np::percentile(&[4., 1., 3., 2.], 5.0), np::median(&[3., 1., 2.]), np::median(&[]), np::mean(&[])), (1.15, Some(2.0), None, None));
    assert_eq!((np::mdd(&[-1., 3., -2., -2., 5.]), np::mdd(&[1., 2.])), (-4.0, 0.0));
}

/// Form of a line: (cycle number, status, decisions). With prompt hash and model like the lines of the new clock.
fn asked(c: i64, status: &str, model: &str) -> J { obj! {"cycle" => iso_ms(c), "at" => iso_ms(c + M), "status" => status, "llm" => model, "prompt_sha256" => "x", "raw" => obj! {"llm" => model}, "decisions" => obj! {}} }
#[test]
fn the_clock_starts_at_the_first_opus_cycle() {
    let (old, opus) = (asked(T0 - H4, "ok", "claude-sonnet-5-5"), asked(T0, "ok", "claude-opus-5-6"));
    assert_eq!(start(&[old.clone(), opus.clone()], false).unwrap(), Some(T0));
    assert_eq!(start(&[old.clone()], false).unwrap(), None);
    // A line that called no model is no cycle · one where Sonnet stood in because Opus could not answer is an Opus cycle
    let missed = obj! {"cycle" => iso_ms(T0), "at" => iso_ms(T0 + M), "status" => "missed"};
    assert!(start(&[missed, asked(T0 + H4, "ok", "claude-opus-5-6")], false).unwrap_err().contains("registration"));
    let instead = asked(T0, "ok", "claude-sonnet-5-5").with("raw", obj! {"llm" => "claude-sonnet-5-5", "fallback_from" => "claude-opus-5-6: limit"});
    assert_eq!(start(&[instead], false).unwrap(), Some(T0));
    assert!(start(&[asked(T0, "ok", "gemini-4-neon-high")], false).unwrap_err().contains("claude-opus-5-6"));
    let us = |c: &str, at: i64| obj! {"cycle" => c, "at" => iso_ms(at), "prompt_sha256" => "x", "raw" => J::Null, "error" => "both failed"};
    assert_eq!(start(&[us("2026-12-24", T0 - DAY), us("2026-12-28", T0 + 3 * DAY)], true).unwrap(), Some(day("2026-12-28") * DAY));
    // For a trade opened before it, neither exit nor entry counts. For the US also the earlier decision filled at the open of the first cycle's day
    let trade = |e: i64, x: i64| [obj! {"type" => "entry", "cycle" => iso_ms(e), "position" => obj! {"entry_ms" => e}}, obj! {"type" => "exit", "cycle" => iso_ms(x), "entry_ms" => e, "exit_ms" => x}];
    let ev = [trade(T0 - H4, T0 + M).to_vec(), trade(T0, T0 + H4).to_vec(), trade(T0 + 4 * M, T0 + H4).to_vec()].concat();
    let (js, ev) = since(&[old, opus], &ev, T0).unwrap();
    assert_eq!((js.len(), ev.len(), ev[1].int("entry_ms").unwrap()), (1, 2, T0 + 4 * M));
}

fn done(exit: i64, pnl: f64) -> Trade { Trade { id: format!("x{exit}"), coin: "BTC".into(), dir: 1.0, sure: 3, entry: exit - H4, exit, gross: pnl, cost: 0.0, funding: 0.0, pnl, flip: -pnl } }
/// Exits are written in symbol order within a cycle — counting goes by time closed, and as written at the same time.
#[test]
fn trades_are_in_the_order_they_closed() {
    let (_, _, x) = one_trade();
    let e = |id: &str, t: i64| x.clone().with("trade_id", id).with("exit_ms", t);
    assert_eq!(trades(&[e("a", 30), e("b", 10), e("c", 30), e("d", 20)]).unwrap().iter().map(|t| t.id.clone()).collect::<String>(), "bdac");
}
/// A shift with the same profit as the real one counts as 'at or above the real one' — all equal gives p = 1.
#[test]
fn an_equal_shift_counts_against_the_ledger() {
    let (_, _, x) = one_trade();
    let s = shift(20, 6, &|k| Ok(vec![x.clone().with("pnl_usd", if k == 7 { -9.0 } else { 5.0 })])).unwrap();
    assert_eq!((s.shifts, s.p, s.null_median), (9, 0.9, 5.0));
}
#[test]
fn cut_where_days_and_trades_are_both_full() {
    let js: Vec<J> = (0..700).map(|k| asked(T0 + k * H4, if k < 2 { "failed" } else { "ok" }, "claude-opus-5-6")).collect();
    let tr = |n: i64, every: i64| (0..n).map(|k| done(T0 + k * every, 1.0)).collect::<Vec<_>>();
    let first = T0 + 2 * H4;      // counted from the first usable decision
    assert_eq!(cutoff(&js, &tr(400, H4), false).unwrap(), Some((first, first + 90 * DAY)));
    assert_eq!(cutoff(&js, &tr(150, 4 * H4), false).unwrap(), Some((first, T0 + 149 * 4 * H4)));      // the 150th comes later than 90 days
    assert_eq!(cutoff(&js, &tr(149, H4), false).unwrap(), None);
    assert_eq!(cutoff(&js[..542], &tr(400, H4), false).unwrap(), None);
    assert_eq!(cutoff(&js[..2], &tr(400, H4), false).unwrap(), None);
    // The US ledger is cut off at 180 days even without 150 trades
    let us: Vec<J> = (0..300).map(|k| obj! {"cycle" => cal::iso(day("2026-12-28") + k), "status" => "ok"}).collect();
    assert_eq!(cutoff(&us, &[], true).unwrap().unwrap().1, (day("2026-12-28") + 180) * DAY);
    let one = |s: &str| pair::cutoff_n(&s.bytes().map(|b| b == b'1').collect::<Vec<_>>());
    assert_eq!((one(&"1".repeat(540)), one(&"1".repeat(539)), one(&("0".repeat(163) + &"1".repeat(400))), one(&("0".repeat(162) + &"1".repeat(378)))), (Some(540), None, None, Some(540)));
    assert_eq!((one(&("0".repeat(170) + &"1".repeat(412))), one(&"0".repeat(2000))), (Some(582), None));
}

#[test]
fn stop_check_counts_what_never_came() {
    let d = |a: &str, b: &str, c: &str| J::Obj([("BTC", a), ("ETH", b), ("SOL", c)].iter().map(|(k, x)| (k.to_string(), if x.is_empty() { J::Null } else { obj! {"direction" => *x} })).collect());
    let row = |k: i64, s: &str, x: J| asked(T0 + k * H4, s, "m").with("decisions", x);
    let js = [row(0, "ok", d("long", "flat", "long")), row(1, "missed", obj! {}), row(2, "failed", d("", "", "")), row(3, "partial", d("short", "", "flat")).with("entry_failed", vec!["SOL"])];
    let s = stop_check(&js, &[], T0 + 3 * H4 + M, false).unwrap();
    assert_eq!((s.num("fail_rate").unwrap(), s.num("top_direction_share").unwrap(), s.num("flat_share").unwrap(), s.int("expected_cycles").unwrap()), (8.0 / 12.0, 2.0 / 3.0, 0.25, 4));
    // Runs one day and stops in silence: everything to the end of the window is missed, and the window ends at 30 days
    let six: Vec<J> = (0..6).map(|k| row(k, "ok", d("long", "short", "flat"))).collect();
    let s = stop_check(&six, &[], T0 + 40 * DAY, false).unwrap();
    assert_eq!((s.int("expected_cycles").unwrap(), s.num("fail_rate").unwrap(), s.get("stop").unwrap()), (180, 174.0 / 180.0, &true.into()));
    let full = |x: &dyn Fn(i64) -> J| stop_check(&(0..181).map(|k| row(k, "ok", x(k))).collect::<Vec<_>>(), &[], T0 + 40 * DAY, false).unwrap().get("stop").unwrap() == &true.into();
    assert!(!full(&|_| d("long", "short", "flat")) && full(&|k| d("long", "long", if k % 4 == 0 { "short" } else { "long" })) && full(&|k| d("flat", "flat", ["long", "flat", "flat", "flat", "flat", "flat", "flat", "flat", "short", "flat", "flat", "flat", "flat", "flat", "flat", "flat"][k as usize % 16])));      // half long, half short, so that only the resting is caught and not one-sidedness
    assert!(stop_check(&[], &[], T0, false).is_err());
    // US: a session without a line and a symbol whose next open was not received are both failures
    let us: Vec<J> = sessions(3).iter().map(|c| obj! {"cycle" => c.as_str(), "status" => "ok", "decisions" => J::Obj(us_book::SYMBOLS.iter().enumerate().map(|(i, s)| (s.to_string(), obj! {"direction" => ["long", "short"][i % 2]})).collect())}).collect();
    let lost = [obj! {"type" => "entry_failed", "cycle" => us[1].str("cycle").unwrap(), "coin" => "SPY"}];
    let s = stop_check(&us, &lost, cycle_ms(&sessions(5)[4]).unwrap(), true).unwrap();
    assert_eq!((s.int("expected_cycles").unwrap(), s.num("fail_rate").unwrap()), (5, 29.0 / 70.0));
}

/// The seven rows of the table in §2 of proposal A.
#[test]
fn rule_a_seven_rows() {
    let want = |d: &str, c: i64| obj! {"direction" => d, "mode" => "trend", "confidence" => c};
    let go = |held, d: &str, c| { let mut n = Blocked::default(); let r = replay::rule_a(held, want(d, c), &mut n).unwrap(); (r.str("direction").unwrap().to_string(), n.entries, n.close_only) };
    let is = |d: &str, a, b| (d.to_string(), a, b);
    for d in ["long", "short"] { assert_eq!(go(None, d, 1), is("flat", 1, 0)) }                    // 1 nothing held · confidence 1 → does not enter
    for c in 2..=5 { assert_eq!(go(None, "short", c), is("short", 0, 0)) }                          // 2 nothing held · 2 or more → enters
    for c in 1..=5 { assert_eq!(go(Some((1, 5)), "long", c), is("long", 0, 0)) }                    // 3 same side → stays
    for c in 1..=5 { assert_eq!(go(Some((1, 3)), "flat", c), is("flat", 0, 0)) }                    // 4 flat → closes
    for at in 1..=5 { assert_eq!(go(Some((1, at)), "short", 1), is("flat", 0, 1)) }                 // 5 opposite, confidence 1 → only closes
    for (at, c) in [(1, 2), (3, 3), (2, 5), (5, 5)] { assert_eq!(go(Some((-1, at)), "long", c), is("long", 0, 0)) }      // 6 opposite, at least that of the entry → enters anew
    for (at, c) in [(3, 2), (5, 4)] { assert_eq!(go(Some((-1, at)), "long", c), is("flat", 0, 1)) } // 7 opposite, less than at the entry → only closes
    assert_eq!(replay::rule_a(Some((1, 3)), J::Null, &mut Blocked::default()).unwrap(), J::Null);      // a failed cycle is as in M61
    assert!(replay::rule_a(None, obj! {"direction" => "long"}, &mut Blocked::default()).is_err());
}
/// Inside a replay: confidence held = the value at the entry, and after only closing, what was refused is not remembered. Exits after the cutoff are left out.
#[test]
fn rule_a_in_the_replay() {
    let flat = |t0: i64, n: i64| Market { bars: COINS.iter().map(|c| (c.to_string(), (0..n).map(|i| (t0 + i * M, [100.0 + (i / 240) as f64 * 0.1, 101.0 + (i / 240) as f64 * 0.1, 99.5, 100.0, 1.0])).collect())).collect(), funding: COINS.iter().map(|c| (c.to_string(), vec![])).collect() };
    let m = flat(T0, 7 * 240 + 5);
    let plan = [("long", 3), ("long", 1), ("short", 2), ("short", 2), ("long", 1), ("long", 2), ("short", 4)];
    let js: Vec<J> = plan.iter().enumerate().map(|(k, (d, c))| asked(T0 + k as i64 * H4, "ok", "m").with("decisions", obj! {"BTC" => obj! {"direction" => *d, "mode" => "trend", "confidence" => *c as i64}})).collect();
    let seq = replay::seq(&js).unwrap();
    let mut n = Blocked::default();
    let when = |ev: Vec<J>| trades(&ev).unwrap().iter().map(|t| ((t.entry - T0) / H4, (t.exit - T0) / H4, t.dir)).collect::<Vec<_>>();
    assert_eq!(when(replay::coins(&seq, 0, &m, None).unwrap()), [(0, 2, 1.0), (2, 4, -1.0), (4, 6, 1.0)]);
    // A long entered with 3 and carried on with 1 is still 3, so a short with 2 only closes → for the next short with 2 nothing is held, so it enters → long 1 only closes → long 2 enters → short 4 flips
    assert_eq!(when(replay::coins(&seq, 0, &m, Some(&mut n)).unwrap()), [(0, 2, 1.0), (3, 4, -1.0), (5, 6, 1.0)]);
    assert_eq!(n, Blocked { entries: 0, close_only: 2 });
    let r = rule_a(&js, &m, T0 + 6 * H4).unwrap();
    let side = |k: &str| r.get("report").unwrap().get(k).unwrap().int("n_trades").unwrap();
    assert_eq!((side("with"), side("without"), r.str("verdict").unwrap()), (2, 2, "no difference seen"));
    let after = r.get("report").unwrap().get("after_registration").unwrap();
    assert_eq!((after.str("from").unwrap(), after.get("with").unwrap().int("n_trades").unwrap()), ("2026-12-27T08:02:00+00:00", 0));      // from cycle 4 (08:02 UTC): the one entered in the fifth closed after the cutoff
}
#[test]
fn rule_a_is_judged_by_day() {
    let d0 = T0 / DAY;
    let on = |l: &[(i64, f64)]| l.iter().map(|(d, p)| done((d0 + d) * DAY + 5, *p)).collect::<Vec<_>>();
    let (up, none) = (on(&[(0, 1.0), (1, 2.0), (2, 1.0)]), on(&[]));
    assert_eq!(compare(&up, &none, d0, d0 + 2).unwrap(), (4.0 / 3.0, 1.0, 2.0));
    let (_, lo, _) = compare(&up, &none, d0, d0 + 9).unwrap();      // a day without a trade goes in as 0
    assert_eq!(lo, 0.0);
    assert_eq!(compare(&up, &up, d0, d0 + 2).unwrap(), (0.0, 0.0, 0.0));
    assert!(compare(&up, &none, d0 + 1, d0 + 2).is_err() && compare(&none, &none, d0 + 2, d0).is_err());
}
/// Compared with registration §3.1, 3 written out again word for word.
#[test]
fn rule_a_interval_is_the_registered_one() {
    let d: Vec<f64> = (0..11).map(|i| ((i * 7919) % 23) as f64 - 9.0).collect();
    let tr: Vec<Trade> = d.iter().enumerate().map(|(i, x)| done((100 + i as i64) * DAY, *x)).collect();
    let (mut s, mut all) = (np::SplitMix64(20_261_227), vec![]);
    for _ in 0..10_000 { let mut a = 0.0; for _ in 0..11 { a += d[(s.next() % 11) as usize] } all.push(a / 11.0) }
    all.sort_by(f64::total_cmp);
    assert_eq!(compare(&tr, &[], 100, 110).unwrap(), (d.iter().sum::<f64>() / 11.0, all[250 - 1], all[9_750 - 1]));
}

// ── checks before a verdict ──
fn one_trade() -> (Market, J, J) {
    let px = |i: i64| if i == 3 { [100.0, 100.2, 97.5, 98.0, 1.0] } else if i > 3 { [98.0; 5] } else { [100.0, 100.5, 99.5, 100.0, 1.0] };
    let m = Market { bars: vec![("BTC".into(), (0..8).map(|i| (T0 + i * M, px(i))).collect())], funding: vec![("BTC".into(), vec![(T0 + M, 0.001)])] };
    let p = at_jobs::ledger::book::Pos { coin: "BTC".into(), dir: 1, mode: "revert".into(), confidence: 3, entry_ms: T0, entry_px: 100.0, peak_px: 100.0, trade_id: "BTC-1".into() };
    let x = at_jobs::ledger::book::Out { ms: T0 + 3 * M, px: 98.0, why: "stop", gaps: 0 };
    let e = at_jobs::ledger::exit_record(&p, &x, "c", &|c, a, b| m.rate(c, a, b));
    let entry = obj! {"type" => "entry", "cycle" => "c", "coin" => "BTC", "position" => p.j()};
    (m, entry, e)
}
#[test]
fn recorded_exits_are_replayed() {
    let (m, i, x) = one_trade();
    let bad = |ev: &[J]| pair::replay_check(ev, &m).unwrap().join("|");
    assert_eq!(bad(&[i.clone(), x.clone()]), "");
    let signal = |t: i64, px: f64| { let g = 1000.0 * (px - 100.0) / 100.0; x.clone().with("reason", "signal").with("exit_ms", t).with("exit_px", px).with("funding_usd", 1.0).with("pnl_usd", g - 1.4 - 1.0) };
    assert_eq!(bad(&[i.clone(), signal(T0 + 2 * M, 100.0)]), "");
    assert!(bad(&[i.clone(), signal(T0 + 5 * M, 98.0)]).contains("differs from the 1-minute replay"));      // the stop should have been hit first
    assert!(bad(&[i.clone(), x.clone().with("pnl_usd", 5.0)]).contains("P&L"));
    assert!(bad(&[i.clone(), x.clone().with("exit_px", 99.5)]).contains("differs from the 1-minute replay"));
    assert!(bad(&[i.clone(), x.clone().with("reason", "trail")]).contains("differs from the 1-minute replay"));
    let px = i.get("position").unwrap().clone().with("entry_px", 99.0);
    assert!(bad(&[i.clone().with("position", px), x.clone()]).contains("entry price"));
    assert!(bad(&[x.clone()]).contains("no entry record"));
    let two = i.get("position").unwrap().clone().with("trade_id", "BTC-2");
    assert!(bad(&[i.clone(), i.clone().with("position", two)]).contains("2 holdings"));
    let f = |x: J| pair::funding_check(&[i.clone(), x], &m).unwrap().dumps();
    assert_eq!(f(x.clone()), r#"{"n": 1, "missing": 0, "sum_diff_usd": 0.0, "max_abs_diff_usd": 0.0}"#);
    assert_eq!(f(x.with("funding_usd", 0.0).with("funding_missing", true)), r#"{"n": 1, "missing": 1, "sum_diff_usd": -1.0, "max_abs_diff_usd": 1.0}"#);
}
fn git(d: &Path, a: &[&str]) -> String {
    let o = Command::new("git").arg("-C").arg(d).args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false"]).args(a).output().unwrap();
    assert!(o.status.success(), "{a:?} {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}
/// A repository that commits the anchors twice and pushes branch anchors to an origin (on the same machine).
fn repo(root: &Path) {
    std::fs::create_dir_all(root.join("origin.git")).unwrap();
    git(&root.join("origin.git"), &["init", "-q", "--bare"]);
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["remote", "add", "origin", root.join("origin.git").to_str().unwrap()]);
    git(root, &["add", "-f", "data/*/anchors.txt"]);
    git(root, &["commit", "-qm", "a1"]);
    git(root, &["branch", "anchors"]);
    git(root, &["push", "-q", "origin", "anchors"]);
}
fn anchor(d: &Path) { let l = lines(&d.join("judgments.jsonl")).unwrap(); std::fs::write(d.join("anchors.txt"), format!("2026-12-27 judgments.jsonl {}\n2026-12-27 judgments.jsonl {} {}\n", l[0].str("hash").unwrap(), l.len(), tail_hash(&l).unwrap())).unwrap() }
#[test]
fn a_changed_ledger_is_not_judged() {
    let root = dir("chain");
    let d = root.join("data/live_judge");
    let js: Vec<J> = (0..4).map(|k| asked(T0 + k * H4, "ok", "m")).collect();
    write(&d, &[("judgments.jsonl", &js)]);
    anchor(&d);
    let bad = || pair::integrity(&d).unwrap().join("|");
    assert_eq!(bad(), "");
    let (f, a) = (d.join("judgments.jsonl"), d.join("anchors.txt"));
    let (good, seal) = (std::fs::read_to_string(&f).unwrap(), std::fs::read_to_string(&a).unwrap());
    let l: Vec<&str> = good.lines().collect();
    let put = |p: &Path, t: &str| std::fs::write(p, t).unwrap();
    put(&f, &good.replacen("\"ok\"", "\"missed\"", 1));
    assert!(bad().contains("the chain is broken (line 1)") && Ledger::read(d.clone()).is_err_and(|e| e.contains("verdict withheld")));
    put(&f, &format!("{}\n", l[..3].join("\n")));      // cutting the tail leaves the chain whole — the anchors catch it
    assert!(bad().contains("is not in the chain"));
    put(&f, good.trim_end());
    assert!(bad().contains("has no end"));
    put(&f, &good);
    put(&a, &seal.replacen(" 4 ", " 3 ", 1));
    assert!(bad().contains("line count"));
    put(&a, &seal.lines().rev().map(|l| format!("{l}\n")).collect::<String>());
    assert!(bad().contains("order goes back"));
    put(&a, "2026-12-27 judgments.jsonl\n");
    assert!(bad().contains("odd format"));
    put(&a, &seal);
    let mut twice = js.clone();
    twice.push(js[3].clone());
    let e = root.join("twice");
    write(&e, &[("judgments.jsonl", &twice)]);
    assert!(pair::integrity(&e).unwrap()[0].contains("the same cycle twice"));
    // git history
    repo(&root);
    let hist = || pair::anchor_history(&root, &[&d]).unwrap().join("|");
    assert_eq!(hist(), "");
    put(&a, &format!("{seal}2026-12-28 judgments.jsonl {}\n", "0".repeat(64)));
    assert_eq!(hist(), "");      // only appended
    put(&a, &seal.replacen("2026-12-27", "2026-12-26", 1));
    assert!(hist().contains("does not continue"));
    git(&root, &["commit", "-qam", "an edit"]);
    assert!(hist().contains("deletes or changes earlier lines"));
    git(&root, &["checkout", "-q", "anchors"]);
    git(&root, &["commit", "-q", "--allow-empty", "-m", "not pushed"]);
    assert!(hist().contains("differs from origin"));
    std::fs::remove_dir_all(root.join("origin.git")).unwrap();
    assert!(pair::anchor_history(&root, &[&d]).is_err());      // when the remote cannot be seen it is not a pass
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn the_sns_judgment_is_void_when_posts_did_not_arrive() {
    let go = |l: &[Option<bool>]| {
        let js: Vec<J> = l.iter().enumerate().map(|(i, x)| asked(T0 + i as i64 * H4, if x.is_some() { "ok" } else { "missed" }, "m")).collect();
        let sn: Vec<J> = l.iter().enumerate().filter_map(|(i, x)| Some(obj! {"cycle" => iso_ms(T0 + i as i64 * H4), "snapshot" => obj! {"bluesky_meta" => obj! {"delivered" => (*x)?}}})).collect();
        let u = pair::undelivered(&js, &sn).unwrap();
        (u.num("delivered_ratio").unwrap(), u.int("max_undelivered_run").unwrap(), *u.get("void").unwrap() == true.into())
    };
    let of = |l: &[(usize, Option<bool>)]| l.iter().flat_map(|(n, x)| vec![*x; *n]).collect::<Vec<_>>();
    let (y, n) = (Some(true), Some(false));
    assert_eq!(go(&of(&[(80, y), (20, n)])), (0.8, 20, false));
    assert!(go(&of(&[(79, y), (21, n)])).2);
    assert!(go(&of(&[(200, y), (24, n), (200, y)])).2 && !go(&of(&[(200, y), (23, n), (200, y)])).2);
    assert_eq!(go(&of(&[(100, y), (12, n), (5, None), (12, n), (100, y)])).1, 24);      // a cycle without a decision neither counts nor breaks the run
    assert!(pair::undelivered(&[], &[]).is_err());
}
#[test]
fn paired_verdict_words() {
    let word = |d: &[f64], own| pair::decide(d, own, 65).str("verdict").unwrap().to_string();
    let half = [vec![3.0; 270], vec![-0.5; 270]].concat();
    assert_eq!((word(&[1.0; 540], 10.0), word(&[1.0; 540], -5.0), word(&half, 10.0), word(&[-1.0; 540], 10.0)), ("pass".into(), "passes relative, fails absolute".into(), "fail".into(), "fail".into()));
}

// ── fetching quotes ──
/// Quotes from the formulas in the form of the exchange's and Yahoo's answers.
fn web(url: &str) -> Res<Vec<u8>> {
    let q = |k: &str| url.split(['?', '&']).find_map(|x| x.strip_prefix(&format!("{k}="))).map(|x| x.to_string());
    let n = |k: &str| q(k).unwrap().parse::<i64>().unwrap();
    if url.contains("yahoo") {
        let s = url.split("/chart/").nth(1).unwrap().split('?').next().unwrap();
        let i = us_book::SYMBOLS.iter().position(|x| *x == s).unwrap();
        let m = umarket(n("period1") / 86_400, n("period2") / 86_400);
        let col = |k: usize| m.bars[i].1.iter().map(|b| b.1[k]).collect::<Vec<f64>>();
        return Ok(obj! {"chart" => obj! {"result" => vec![obj! {"meta" => obj! {"gmtoffset" => -18_000i64}, "timestamp" => m.bars[i].1.iter().map(|b| b.0 / 1000 + 52_200).collect::<Vec<i64>>(),
            "indicators" => obj! {"quote" => vec![obj! {"open" => col(0), "high" => col(1), "low" => col(2), "close" => col(3), "volume" => col(4)}]}}]}}.dumps().into_bytes());
    }
    let (c, a, b) = (q("symbol").unwrap().replace("USDT", ""), n("startTime"), n("endTime"));
    if url.contains("fundingRate") { return Ok(J::Arr((a.div_euclid(28_800_000)..=b / 28_800_000).filter(|k| k * 28_800_000 >= a).map(|k| obj! {"fundingTime" => k * 28_800_000, "fundingRate" => format!("{}", 0.0001 * (k % 3 - 1) as f64)}).collect()).dumps().into_bytes()) }
    let (i, a) = (COINS.iter().position(|x| **x == c).unwrap(), (a + M - 1).div_euclid(M) * M);
    Ok(J::Arr((0..1500).map(|k| a + k * M).take_while(|t| *t <= b).map(|t| bar_j(&(t, bar(price(i, t), price(i, t + M), 0.05)))).collect()).dumps().into_bytes())
}
fn never(u: &str) -> Res<Vec<u8>> { panic!("prices fetched before it is time {u}") }
#[test]
fn short_or_odd_prices_are_not_judged() {
    let (d, b) = (dir("prices"), T0 + 2 * DAY);
    let m = replay::load_coins(&web, &d.join("ok"), T0, b).unwrap();
    assert_eq!((m.bars[2].1.len(), m.bars[2].1.clone(), m.funding[0].1.len()), (2880, market(T0, b).bars[2].1.clone(), 6));
    replay::load_coins(&never, &d.join("ok"), T0, b).unwrap();      // what was fetched once is used again
    let f = d.join(format!("ok/ETH_{T0}_{b}.json"));
    std::fs::write(&f, std::fs::read_to_string(&f).unwrap().replacen(&format!("[{},", T0 + 700 * M), "[1,", 1)).unwrap();
    assert!(replay::load_coins(&never, &d.join("ok"), T0, b).is_err_and(|e| e.contains("no 1-minute bars")));      // a stored file is checked again too
    let n = Cell::new(0);
    let bad = |what: &str, edit: &dyn Fn(&str, J) -> J, why: &str| {
        n.set(n.get() + 1);
        let get = |u: &str| Ok(edit(u, js::parse(&String::from_utf8(web(u)?).unwrap())?).dumps().into_bytes());
        let at = d.join(n.get().to_string());
        let e = replay::load_coins(&get, &at, T0, b).err().unwrap_or_default();
        assert!(e.contains(why), "{what}: {e}");
        assert_eq!(std::fs::read_dir(&at).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().starts_with("BTC_funding") == why.contains("is empty or out of order")).count(), 0, "{what}: a wrong answer was kept");
    };
    let bars = |u: &str| u.contains("klines");
    let drop = |j: J, k: usize| J::Arr(j.arr().iter().enumerate().filter(|x| x.0 != k).map(|x| x.1.clone()).collect());
    bad("empty answer", &|u, j| if bars(u) { J::Arr(vec![]) } else { j }, "no 1-minute bars");
    bad("short answer", &|u, j| if bars(u) && u.contains(&format!("startTime={}", T0 + 1500 * M)) { J::Arr(vec![]) } else { j }, "no 1-minute bars");
    bad("hole in the middle", &|u, j| if bars(u) { drop(j, 700) } else { j }, "no 1-minute bars");
    bad("value 0", &|u, j| if bars(u) { let mut v = j.arr().to_vec(); v[3] = J::Arr(vec![v[3].arr()[0].clone(), 0.0.into(), 1.0.into(), 0.0.into(), 1.0.into(), 1.0.into()]); J::Arr(v) } else { j }, "odd bar");
    bad("refused", &|u, j| if bars(u) { obj! {"code" => -1003i64, "msg" => "too many"} } else { j }, "거절");
    bad("funding hole", &|u, j| if bars(u) { j } else { drop(j, 2) }, "is empty or out of order");
    bad("funding empty answer", &|u, j| if bars(u) { j } else { J::Arr(vec![]) }, "is empty or out of order");
    let day = |c: &str| cycle_ms(c).unwrap();
    assert!(replay::load_us(&web, &d.join("us"), day("2026-12-28"), day("2027-02-01")).is_ok());
    let short = |u: &str| web(&u.replace("period2=", "period2=1798700000&x="));
    assert!(replay::load_us(&short, &d.join("us2"), day("2026-12-28"), day("2027-02-01")).is_err_and(|e| e.contains("no daily bars")));
    assert!(replay::load_us(&|_| Err("blocked".into()), &d.join("us3"), day("2026-12-28"), day("2027-02-01")).is_err());
    std::fs::remove_dir_all(d).unwrap();
}

// ── commands from end to end ──
/// Ledger events with the entry rows restored from the exits a replay gave.
fn events_of(ex: &[J], shift: i64) -> Vec<J> {
    let mut l: Vec<(i64, i32, J)> = vec![];
    for e in ex {
        let i = |k: &str| e.int(k).unwrap();
        let p = J::Obj(["coin", "direction", "mode", "confidence", "entry_ms", "entry_px", "peak_px", "trade_id"].iter().map(|k| (k.to_string(), e.get(if *k == "peak_px" { "entry_px" } else { k }).unwrap().clone())).collect());
        let c = if shift > 0 { iso_ms(i("entry_ms") - shift) } else { cal::iso(i("entry_ms") / DAY) };
        l.push((i("entry_ms"), 1, obj! {"type" => "entry", "coin" => e.str("coin").unwrap(), "position" => p, "cycle" => c}));
        l.push((i("exit_ms"), 0, e.clone()));
    }
    l.sort_by_key(|x| (x.0, x.1));
    l.into_iter().map(|x| x.2).collect()
}
/// A large trade opened before the new clock (mixed into a verdict it would show at once) and one decision line before it.
fn before(us: bool) -> (J, Vec<J>) {
    let t = if us { day("2026-12-28") * DAY } else { T0 - H4 + 4 * M };
    let e = obj! {"type" => "exit", "cycle" => if us { "2026-12-28".into() } else { iso_ms(T0) }, "trade_id" => "old", "coin" => if us { "SPY" } else { "BTC" }, "direction" => 1i64, "mode" => "trend", "confidence" => 5i64, "entry_ms" => t, "entry_px" => 100.0, "exit_ms" => T0 + 3 * DAY, "exit_px" => 100.0,
        "reason" => "signal", "ret_gross" => 1000.0, "cost_usd" => 1.4, "funding_usd" => 0.0, "funding_missing" => false, "pnl_usd" => 1e6, "flip_pnl_usd" => -1e6};
    let c = if us { "2026-12-24".to_string() } else { iso_ms(T0 - H4) };
    (obj! {"cycle" => c, "at" => iso_ms(T0 - H4 + M), "status" => "ok", "llm" => "gemini-4-neon-high", "prompt_sha256" => "x", "raw" => obj! {"llm" => "gemini-4-neon-high"}, "decisions" => obj! {}}, events_of(&[e], if us { 0 } else { 4 * M }))
}
/// The three coin ledgers: n cycles. edit = changes a decision line (ledger number, cycle, line).
fn ledgers(root: &Path, n: usize, edit: &dyn Fn(usize, usize, J) -> J) {
    let (c, m) = (cycles(n), market(T0, T0 + n as i64 * H4));
    for (k, name) in ["live_judge", "live_judge_pos", "live_judge_sns"].iter().enumerate() {
        let sn: Vec<J> = snaps(&c, k as u64).into_iter().map(|s| { let mut x = obj! {"asof" => s.str("cycle").unwrap(), "market" => obj! {}, "fear_greed" => J::Null, "errors" => obj! {}}.merge(s.get("snapshot").unwrap().clone()); if k != 2 { x.pop("bluesky"); x.pop("bluesky_meta"); } s.with("snapshot", x) }).collect();
        let js: Vec<J> = rows(&COINS, &c, k as u64).into_iter().enumerate().map(|(i, j)| {
            let j = j.with("at", iso_ms(T0 + i as i64 * H4 + M));
            let Some(s) = sn.iter().find(|s| s.get("cycle") == j.get("cycle")) else { return j };
            let mut j = j.with("raw", obj! {"llm" => "claude-opus-5-6"});
            if k == 1 { j.set("positions_shown", obj! {}) }
            let sha = at_data::sha::sha256(judge::prompt(s.get("snapshot").unwrap(), j.get("positions_shown")).unwrap().as_bytes());
            edit(k, i, j.with("prompt_sha256", sha))
        }).collect();
        let ev = events_of(&replay::coins(&replay::seq(&js).unwrap(), 0, &m, None).unwrap(), 4 * M);
        let (old, big) = before(false);
        let tries: Vec<J> = c.iter().chain([&c[9]]).map(|c| obj! {"cycle" => c.as_str()}).collect();
        write(&root.join("data").join(name), &[("judgments.jsonl", &[vec![old], js].concat()), ("events.jsonl", &[big, ev].concat()), ("snapshots.jsonl", &sn), ("attempts.jsonl", &tries)]);
        anchor(&root.join("data").join(name));
    }
}
fn ask<'a>(root: &Path, which: &str, now: i64, get: at_jobs::ledger::collect::Fetch<'a>) -> Ask<'a> { Ask { which: which.into(), stop: false, rule_a: false, data: root.join("data"), root: root.into(), now, get } }
fn result(root: &Path, f: &str) -> J { js::parse(&std::fs::read_to_string(root.join("results").join(f)).unwrap()).unwrap() }

#[test]
fn before_its_time_only_the_count_is_told() {
    let root = dir("early");
    ledgers(&root, 100, &|_, _, j| j);
    let now = T0 + 99 * H4 + 90 * M;
    let say = |which: &str, stop, rule_a| run(&Ask { stop, rule_a, ..ask(&root, which, now, &never) });
    let n = lines(&root.join("data/live_judge/events.jsonl")).unwrap().iter().filter(|e| e.str("type").unwrap() == "exit").count() - 1;
    let from = "2026-12-26T16:02:00+00:00";
    assert_eq!(say("coin", false, false).unwrap(), (format!("not yet: new clock (from {from}) 16/90 days · closed {n}/150 — no verdict"), 2));
    assert_eq!(say("coin", false, true).unwrap(), (format!("not yet: new clock (from {from}) 16/90 days · closed {n}/150 — no verdict (proposal A only after M61 has reached its verdict)"), 2));
    for w in ["coin", "pos", "sns"] { assert_eq!(say(w, true, false).unwrap(), (format!("not yet: day 16.6 of the new clock (from {from}) — the operation check comes once, after 30 days"), 2)) }
    assert_eq!(say("pos", false, false).unwrap(), (format!("not yet: {from} on, 100 cycles written — the verdict needs 543 of them and both ledgers deciding in at least 70%"), 2));
    assert!(!root.join("results").exists());
    assert!(say("pos", false, true).is_err() && say("coin", true, true).is_err() && say("x", false, false).is_err() && say("us", false, false).is_err());      // a ledger that is not there = an error
    // US: there is no first Opus cycle yet
    write(&root.join("data/live_judge_us"), &[("judgments.jsonl", &[before(true).0])]);
    assert_eq!(say("us", false, false).unwrap(), ("nothing yet: the first cycle of the new clock (Opus) is not in the ledger — no verdict, no check".into(), 2));
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn a_full_clock_is_judged_once() {
    let root = dir("full");
    // Twenty more cycles are recorded after the cutoff (540). Only one cycle in three enters — trades held long make the shifted replays slow, and the comparison above covers them already
    ledgers(&root, 560, &|_, i, j| if i % 3 == 2 || !judged(&j) { j } else { let d = j.get("decisions").unwrap().obj().iter().map(|(c, x)| (c.clone(), if *x == J::Null { J::Null } else { obj! {"direction" => "flat", "mode" => "flat", "confidence" => 3i64} })).collect(); j.with("decisions", J::Obj(d)) });
    repo(&root);
    let (now, cut) = (T0 + 560 * H4, iso_ms(T0 + 90 * DAY));
    let go = |which: &str, rule_a| run(&Ask { rule_a, ..ask(&root, which, now, &web) });
    assert_eq!(run(&Ask { stop: true, ..ask(&root, "coin", now, &never) }).unwrap().1, 0);
    let (line, code) = go("coin", false).unwrap();
    let r = result(&root, "m61/verdict.json");
    assert_eq!((r.str("cutoff").unwrap(), r.num("days").unwrap(), r.get("timing_met").unwrap(), line.contains(r.str("verdict").unwrap()), code == 0), (cut.as_str(), 90.0, &true.into(), true, *r.get("pass").unwrap() == true.into()));
    let ev = lines(&root.join("data/live_judge/events.jsonl")).unwrap();
    let want: Vec<f64> = trades(&ev).unwrap().iter().filter(|t| t.id != "old" && t.exit <= T0 + 90 * DAY).map(|t| t.pnl).collect();
    assert_eq!((r.int("n_trades").unwrap() as usize, r.num("pnl_usd").unwrap()), (want.len(), np::sum(&want)));
    assert_eq!(r.get("recheck").unwrap().get("replay").unwrap().arr().len(), 0);
    assert!(go("coin", false).unwrap_err().contains("already judged"));
    go("coin", true).unwrap();
    let a = result(&root, "m61/rule_a.json");
    assert_eq!((a.str("cutoff").unwrap(), a.get("report").unwrap().get("without").unwrap().int("n_trades").unwrap()), (cut.as_str(), want.len() as i64));
    assert!(a.get("report").unwrap().int("blocked_entries").unwrap() > 0 && go("coin", true).is_err());
    for (w, f) in [("pos", "m65"), ("sns", "m66")] {
        go(w, false).unwrap();
        let r = result(&root, &format!("{f}/verdict.json"));
        assert_eq!((r.str("cutoff").unwrap(), r.int("n_cycles").unwrap(), r.int("seed").unwrap()), (cut.as_str(), 540, if w == "pos" { 65 } else { 66 }));
        let p = r.get("report_only").unwrap();
        assert_eq!((p.int("m61_open_at_start").unwrap(), p.get("prompt_mismatch").unwrap().dumps().as_str(), p.get("variant").unwrap().get("retried_cycles").unwrap().dumps()), (1, r#"{"variant": [], "m61": []}"#, format!("{{\"{}\": 2}}", iso_ms(T0 + 9 * H4))));
        assert!(r.num("own_pnl").unwrap().abs() < 1e5 && p.get("corr_with_m65_d").is_some() == (w == "sns"));
        assert_eq!(r.get("inputs").unwrap().get("cache_sha256").unwrap().obj().len(), 6);
    }
    // No verdict when the anchors differ from the remote
    std::fs::remove_dir_all(root.join("results/m65")).unwrap();
    git(&root, &["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&root, &["branch", "-f", "anchors", "main"]);
    assert!(go("pos", false).unwrap_err().contains("anchor history failed"));
    std::fs::remove_dir_all(root).unwrap();
}
/// When the baseline ledger (M61) is caught by the operation check there is no paired verdict either.
#[test]
fn no_baseline_no_verdict() {
    let root = dir("stopped");
    ledgers(&root, 543, &|k, _, j| if k > 0 || !judged(&j) { j } else { j.with("decisions", J::Obj(COINS.iter().map(|c| (c.to_string(), obj! {"direction" => "long", "mode" => "trend", "confidence" => 3i64})).collect())) });
    let now = T0 + 543 * H4;
    // It is not time until line 543 (two cycles after the cutoff) is written
    let short = dir("one_short");
    ledgers(&short, 542, &|_, _, j| j);
    assert!(run(&ask(&short, "pos", now, &never)).unwrap().0.starts_with("not yet: 2026-12-26T16:02:00+00:00 on, 542 cycles written"));
    std::fs::remove_dir_all(short).unwrap();
    assert_eq!(run(&ask(&root, "pos", now, &never)).unwrap(), ("no verdict: the base ledger (M61) was stopped at the operation check".into(), 2));
    for (stop, rule_a) in [(false, false), (true, false), (false, true)] {
        assert_eq!(run(&Ask { stop, rule_a, ..ask(&root, "coin", now, &never) }).unwrap(), ("operation check (30 days from 2026-12-26T16:02:00+00:00): stop — no verdict for this ledger".into(), 2));
    }
    std::fs::remove_dir_all(root).unwrap();
}
fn us_ledger(root: &Path, n: usize) -> Vec<String> {
    let c = sessions(n);
    let m = umarket(day(&c[0]), day(&c[n - 1]));
    let js: Vec<J> = rows(&us_book::SYMBOLS, &c, 0).into_iter().map(|j| if j.get("decisions").is_some() { let a = day(j.str("cycle").unwrap()) * DAY + 22 * 3_600_000; j.with("at", iso_ms(a)).with("prompt_sha256", "x").with("raw", obj! {"llm" => "claude-opus-5-6"}) } else { j }).collect();
    let ev = events_of(&replay::us(&replay::seq(&js).unwrap(), 0, &m).unwrap(), 0);
    let (old, big) = before(true);
    write(&root.join("data/live_judge_us"), &[("judgments.jsonl", &[vec![old], js].concat()), ("events.jsonl", &[big, ev].concat())]);
    c
}
#[test]
fn the_us_ledger_is_judged_by_sessions() {
    let root = dir("us_run");
    let c = us_ledger(&root, 70);
    let now = (day(&c[69]) + 1) * DAY;
    let (line, _) = run(&ask(&root, "us", now, &web)).unwrap();
    let r = result(&root, "m62/verdict.json");
    assert_eq!((r.str("clock_from").unwrap(), r.str("cutoff").unwrap(), r.num("days").unwrap()), ("2026-12-28", "2027-03-29", 91.0), "{line}");      // day 90 (3-28) is a Sunday
    assert!(r.num("pnl_usd").unwrap().abs() < 1e5 && r.num("ledger_minus_replay_usd").unwrap() == 0.0 && r.get("by_group").is_some());
    std::fs::remove_dir_all(root).unwrap();
}

/// For comparing copies of the real ledgers with the old evaluator: EVAL = a folder with live_judge, live_judge_pos, live_judge_sns and live_judge_us. The quotes are the formulas above, so the numbers are no results, but profits written in the ledgers are mixed in → the caller reads the output and says only same or differs.
#[test]
#[ignore]
fn cells_of_a_copy() {
    let root = PathBuf::from(std::env::var("EVAL").unwrap());
    let l = |n: &str| Ledger::read(root.join(n)).unwrap();
    let span = |l: &Ledger| (cycle_ms(l.js[0].str("cycle").unwrap()).unwrap(), cycle_ms(l.js.last().unwrap().str("cycle").unwrap()).unwrap());
    let (coin, us) = (l("live_judge"), l("live_judge_us"));
    let ((a, b), (ua, ub)) = (span(&coin), span(&us));
    let mut out = obj! {"coin" => coin_cells(&coin.js, &coin.ev, &market(a, b + 5 * M), (b - a) as f64 / DAY as f64, b + 90 * M), "us" => us_cells(&us.js, &us.ev, &umarket(ua / DAY, ub / DAY), ((ub - ua) / DAY) as f64, ub + DAY)};
    for w in ["pos", "sns"] {
        let x = l(&format!("live_judge_{w}"));
        let (a, b) = span(&x);
        let c: Vec<i64> = (a..=b).step_by(H4 as usize).collect();
        let keep = |l: &Ledger| { let (js, ev) = since(&l.js, &l.ev, a).unwrap(); Ledger { dir: l.dir.clone(), js, ev: ev.into_iter().filter(|e| e.int("exit_ms").unwrap_or(0) <= b && e.get("position").is_none_or(|p| p.int("entry_ms").unwrap() <= b)).collect() } };
        out.set(w, pair_cells(w, &keep(&x), &keep(&coin), &c, &market(a, b + 5 * M)));
    }
    println!("@@{}", out.dumps());
}
