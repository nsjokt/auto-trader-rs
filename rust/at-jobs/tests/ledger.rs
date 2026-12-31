//! The LLM judgement ledgers — compared to the character with the answers of the old Python code (tests/data/ledger_gold.json, made on 12-26 with scripts/live_judge*). Recalculating the whole operating record = the ignored test at the bottom.
use at_jobs::ledger::book::{self, broken, lines, settle, Bar, Pos, Txn};
use at_jobs::ledger::js::{self, repr, round, J};
use at_jobs::ledger::{collect, judge, llm, run_cycle, social, us, watch, xml, World};
use at_jobs::{obj, Res};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

fn gold() -> J { js::parse(include_str!("data/ledger_gold.json")).unwrap() }
fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("at_led_{name}_{}", std::process::id()));
    std::fs::remove_dir_all(&d).ok();
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn s(j: &J) -> &str { j.s().unwrap() }
fn hexf(x: &str) -> f64 {      // float.hex()
    let (neg, x) = x.strip_prefix('-').map_or((false, x), |y| (true, y));
    let (m, e) = x[2..].split_once('p').unwrap();
    let (i, f) = m.split_once('.').unwrap_or((m, "0"));
    let mant = u64::from_str_radix(&format!("{i}{f:0<13}"), 16).unwrap() as f64;
    let e: i32 = e.parse::<i32>().unwrap() - 52;
    let v = if e < -1000 { mant * 2f64.powi(-1000) * 2f64.powi(e + 1000) } else { mant * 2f64.powi(e) };
    if neg { -v } else { v }
}
fn bars_of(j: &J) -> Vec<Bar> { j.arr().iter().map(|r| { let v = r.arr(); (v[0].i().unwrap(), std::array::from_fn(|i| v[i + 1].n().unwrap())) }).collect() }

#[test]
fn text_is_what_python_wrote() {
    let g = gold();
    for x in g.get("repr").unwrap().arr() { assert_eq!(repr(hexf(s(&x.arr()[0]))), s(&x.arr()[1])) }
    // When two numbers of the same length are equally near, the even one (Yahoo's float32 values — Rust writes …813)
    for (x, r) in [(771.42999267578125, "771.4299926757812"), (-771.42999267578125, "-771.4299926757812"), (0.0, "0.0"), (-0.0, "-0.0"), (1e15, "1000000000000000.0"), (1e16, "1e+16"), (1e-4, "0.0001"), (1e-5, "1e-05"), (5e-324, "5e-324"), (-0.05, "-0.05")] { assert_eq!(repr(x), r) }
    for x in g.get("round").unwrap().arr() { let v = x.arr(); assert_eq!(repr(round(hexf(s(&v[0])), v[1].i().unwrap() as usize)), s(&v[2]), "{v:?}") }
    for x in g.get("json").unwrap().arr() {
        let (v, j) = (x.arr(), js::parse(s(&x.arr()[0])).unwrap());
        assert_eq!([j.dumps(), j.ascii(), j.compact(), j.sorted(), j.indented()], [1, 2, 3, 4, 5].map(|i| s(&v[i]).to_string()));
    }
    for x in g.get("json_bad").unwrap().arr() { assert!(js::parse(s(x)).is_err(), "{x:?}") }
    assert!(js::parse(&"[".repeat(100_000)).is_err());
    assert_eq!(js::prefix("{\"a\":1}{\"a\":2}").unwrap(), (obj! {"a" => 1i64}, 7));
    assert_eq!(js::parse("\"\\ud800x\\u00e9\"").unwrap(), J::from("\u{fffd}xé"));
    let j = obj! {"a" => 1i64, "b" => 2i64}.with("a", 3i64).merge(obj! {"c" => J::Null, "b" => 4i64});
    assert_eq!(j.compact(), r#"{"a":3,"b":4,"c":null}"#);
}

#[test]
fn feeds_and_dates() {
    let g = gold();
    for x in g.get("mail").unwrap().arr() { assert_eq!(xml::mail_date(s(&x.arr()[0])), x.arr()[1].i(), "{x:?}") }
    for x in g.get("xml").unwrap().arr() {
        let want = &x.arr()[1];
        match xml::items(s(&x.arr()[0]).as_bytes()) {
            Err(e) => assert_eq!(*want, J::from("error"), "{x:?} {e}"),
            Ok(v) => assert_eq!(J::Arr(v.into_iter().map(|i| J::Arr(vec![i.title.into(), i.date.into()])).collect()), *want, "{x:?}"),
        }
    }
    let latin: Vec<u8> = "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a><item><title>caf\u{e9}</title></item></a>".chars().map(|c| c as u8).collect();
    assert_eq!(xml::items(&latin).unwrap()[0].title.as_deref(), Some("café"));
    assert!(xml::items(b"<a>\xff</a>").is_err());
}

#[test]
fn social_rules() {
    let g = gold();
    for x in g.get("text").unwrap().arr() {
        let v = x.arr();
        assert_eq!(social::norm(s(&v[0])), s(&v[1]), "{x:?}");
        assert_eq!(J::from(["BTC", "ETH", "SOL"].map(|c| social::mentions(c, s(&v[0]))).to_vec()), v[2], "{x:?}");
    }
    for x in g.get("when").unwrap().arr() { assert_eq!(social::when(s(&x.arr()[0])), x.arr()[1].i(), "{x:?}") }
}

#[test]
fn inputs_and_prompts() {
    let (g, c) = (gold(), gold().get("collect").unwrap().clone());
    let asof = c.int("asof_us").unwrap();
    let net = |k: &'static str| { let c = c.clone(); move |u: &str| -> Res<Vec<u8>> { c.get(k).unwrap().get(u).map(|b| s(b).as_bytes().to_vec()).ok_or_else(|| "none".into()) } };
    let mut snap = collect::collect(asof, &net("net"), &|| 1_798_257_720_123_456).unwrap();
    let fetched = snap.pop("fetched_at").unwrap();
    assert_eq!((fetched.obj().len(), fetched.str("BTC:4h").unwrap()), (16, "2026-12-26T04:02:00.123+00:00"));
    assert_eq!(judge::sources(&snap), *c.get("errors").unwrap());
    let errors = snap.pop("errors").unwrap();
    assert_eq!(snap.dumps(), c.str("snap").unwrap());
    let snap = snap.with("errors", errors);

    let slept = RefCell::new(vec![]);
    let (b, e, mut m) = social::bluesky(asof, &net("bsky"), &|x| slept.borrow_mut().push(x), asof);
    assert_eq!((m.pop("collected_at"), slept.into_inner()), (Some(J::from("2026-12-26T04:02:00.123457+00:00")), vec![1.5; 3]));
    let want = js::parse(c.str("social").unwrap()).unwrap();
    assert_eq!((&b, &judge::sources(&obj! {"errors" => e.clone()})), (&want.arr()[0], &want.arr()[1]));
    assert_eq!(m.dumps(), want.arr()[2].dumps());

    // The posts are kept apart, compressed; the snapshot holds only name and fingerprint
    let d = dir("raw");
    let full = social::attach(snap.clone(), asof, &net("bsky"), &|_| (), asof, &d.join("raw")).unwrap();
    let meta = full.get("bluesky_meta").unwrap();
    assert_eq!((meta.str("raw_file").unwrap(), meta.get("raw").is_none()), ("20261226T040200Z.json.gz", true));
    let f = d.join("raw/20261226T040200Z.json.gz");
    assert_eq!(meta.str("raw_sha256").unwrap(), at_data::sha::sha256(&std::fs::read(&f).unwrap()));
    let un = std::process::Command::new("gzip").args(["-dc"]).arg(&f).output().unwrap();
    assert!(String::from_utf8(un.stdout).unwrap().starts_with("{\"asof\": \"2026-12-26T04:02:00.123457+00:00\", \"raw\": {\"bitcoin\": [{\"uri\": ") && std::fs::read_dir(d.join("raw")).unwrap().count() == 1);

    // Four prompts: coins · nothing held · holdings · SNS
    let sha = |p: String| at_data::sha::sha256(p.as_bytes());
    let pos = js::parse(r#"{"BTC": {"direction": "long", "entry_px": 50000.0, "unrealized_pct": null, "trail_armed": true}}"#).unwrap();
    let got = [judge::prompt(&snap, None), judge::prompt(&snap, Some(&obj! {})), judge::prompt(&snap, Some(&pos)), judge::prompt(&full, None)].map(|p| J::from(sha(p.unwrap())));
    assert_eq!(J::Arr(got.to_vec()), *g.get("prompt").unwrap());
    assert!(judge::prompt(&obj! {"asof" => "x"}, None).is_err());
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn answers_are_read_the_same_way() {
    let g = gold();
    for x in g.get("parse").unwrap().arr() {
        let (dec, fail) = judge::parse(&js::parse(s(&x.arr()[0])).unwrap(), &collect::COINS);
        assert_eq!(J::Arr(vec![dec, fail]).dumps(), s(&x.arr()[1]), "{x:?}");
    }
    let v = g.get("schema").unwrap().arr();
    assert_eq!([judge::schema(&collect::COINS).ascii(), judge::schema(&us::SYMBOLS).ascii()], [0, 1].map(|i| s(&v[i]).to_string()));
}

#[test]
fn exits_match_on_random_paths() {
    let g = gold();
    let p = |x: &[J]| Pos { coin: "X".into(), dir: x[0].i().unwrap(), mode: s(&x[1]).into(), confidence: 3, entry_ms: 0, entry_px: 100.0, peak_px: 100.0, trade_id: "x".into() };
    let same = |x: &[J], got: Result<Pos, book::Out>| match got {
        Ok(q) => assert_eq!((Some(q.peak_px), &J::Null), (x[4].n(), &x[5]), "{x:?}"),
        Err(o) => assert_eq!(obj! {"exit_ms" => o.ms, "exit_px" => o.px, "reason" => o.why, "gap_minutes" => o.gaps}, x[5], "{x:?}"),
    };
    for x in g.get("settle").unwrap().arr() { let x = x.arr(); same(x, settle(&Pos { entry_ms: 1_796_832_180_000, ..p(x) }, &bars_of(&x[2]), x[3].i().unwrap()).unwrap()) }
    for x in g.get("daily").unwrap().arr() { let x = x.arr(); same(x, us::settle_daily(&Pos { entry_ms: 1_796_774_400_000, ..p(x) }, &bars_of(&x[2]), x[3].i().unwrap()).unwrap()) }
    assert!(settle(&Pos { mode: "x".into(), ..p(&[J::from(1i64), J::from("trend")]) }, &[], 0).is_err());
}

const MIN: i64 = 60_000;
fn px(coin: &str, t: i64) -> f64 {
    let (m, k) = (t / MIN, match coin { "BTC" => 7, "ETH" => 11, _ => 13 });
    100.0 + ((m * k) % 97) as f64 / 100.0 + ((m * k / 7) % 1400 - 700).abs() as f64 / 100.0
}
fn fake_bars(c: &str, a: i64, b: i64) -> Vec<Bar> {
    (0..).map(|i| (a + MIN - 1).div_euclid(MIN) * MIN + i * MIN).take_while(|t| *t < b).map(|t| { let (o, e) = (px(c, t), px(c, t + MIN)); (t, [o, o.max(e) + 0.05, o.min(e) - 0.05, e, 1.0]) }).collect()
}
/// Runs one cycle of the script.
fn step(root: &Path, base: &J, x: &J, show: bool) -> Res<J> {
    let (now, end, called) = (x.int("now")?, x.int("end")?, Cell::new(0));
    let has = |k: &str, c: &str| x.get(k).unwrap().arr().contains(&J::from(c));
    let run = |_: &str, _: &J| x.some("raw").map(|r| js::parse(s(r)).unwrap()).ok_or("RuntimeError('못 부름')".to_string());
    run_cycle(now, root, &World {
        clock: &|| { called.set(called.get() + 1); if called.get() == 1 { x.int("start").unwrap() } else { end } }, sleep: &|_| (), who: Some((77, at_data::sha::sha256(b"box")[..8].into())),
        collect: &|t| Ok(base.clone().with("asof", at_runtime::replay::iso_utc(t)).with("errors", obj! {})), judge: &|s, p| judge::coins(s, p, &run),
        bars: &|c, a, b| if x.get("no_path") == Some(&J::Bool(true)) && b - a != MIN || has("bad_bars", c) || has("bad_entry", c) && b - a == MIN { Err("RuntimeError('봉')".into()) } else { Ok(fake_bars(c, a, b)) },
        funding: &|_, a, b| if x.get("bad_funding") == Some(&J::Bool(true)) { Err("펀딩".into()) } else { Ok((a.div_euclid(28_800_000) + 1..=b.div_euclid(28_800_000)).fold(0.0, |z, k| z + 0.0001 * (k % 3 - 1) as f64)) },
    }, show)
}
fn read(p: PathBuf) -> String { std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())) }

#[test]
fn whole_book_line_by_line() {
    let g = gold();
    let base = js::parse(g.get("collect").unwrap().str("snap").unwrap()).unwrap();
    for (show, key) in [(false, "book"), (true, "book_pos")] {
        let (root, want) = (dir(key), g.get(key).unwrap());
        for x in g.get("script").unwrap().arr() { step(&root, &base, x, show).unwrap(); }
        for f in ["attempts.jsonl", "events.jsonl", "judgments.jsonl", "state.json"] {
            for (i, (a, b)) in read(root.join(f)).split('\n').zip(want.str(f).unwrap().split('\n')).enumerate() { assert_eq!(a, b, "{key} {f} {i}") }
            assert_eq!(read(root.join(f)).len(), want.str(f).unwrap().len());
        }
        assert_eq!(at_data::sha::sha256(read(root.join("snapshots.jsonl")).as_bytes()), want.str("snapshots.sha").unwrap());
        assert!(!root.join("commit.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn a_position_that_could_not_be_checked_is_left_alone() {
    let g = gold();
    let base = js::parse(g.get("collect").unwrap().str("snap").unwrap()).unwrap();
    let (root, script) = (dir("blind"), g.get("script").unwrap().arr());
    for x in &script[..2] { step(&root, &base, x, false).unwrap(); }
    let open = |r: &Path| js::parse(&read(r.join("state.json"))).unwrap().get("positions").unwrap().clone();
    let before = open(&root);
    assert!(!before.obj().is_empty());
    let turned = |c: &str| if before.get(c).is_some_and(|p| p.int("direction").unwrap() > 0) { "short" } else { "long" };      // the model says to flip all of them
    let raw = obj! {"num_turns" => 1i64, "response" => J::Obj(collect::COINS.iter().map(|c| (c.to_string(), obj! {"direction" => turned(c), "mode" => "trend", "confidence" => 3i64, "reason" => "r"})).collect()).dumps()};
    let row = lines(&{ step(&root, &base, &script[2].clone().with("bad_bars", J::Arr(vec![])).with("bad_entry", J::Arr(vec![])).with("no_path", true).with("raw", raw.dumps()), false).unwrap(); root.join("judgments.jsonl") }).unwrap().pop().unwrap();
    // A holding whose 1m path did not come is not touched in that cycle (even if the open to fill at came)
    for (c, p) in before.obj() { assert_eq!(open(&root).get(c), Some(p)) }
    assert_eq!(row.get("settle_failed").unwrap().arr().len(), before.obj().len());
    assert_eq!(row.str("status").unwrap(), if before.obj().len() == 3 { "failed" } else { "partial" });
    std::fs::remove_dir_all(root).unwrap();
}

/// 1m bars that are a 200 but empty or short at the end were not seen — that is not 'no exit condition hit'.
#[test]
fn a_short_minute_answer_is_not_a_checked_position() {
    let g = gold();
    let base = js::parse(g.get("collect").unwrap().str("snap").unwrap()).unwrap();
    let script = g.get("script").unwrap().arr();
    for (n, short) in [("empty", 0i64), ("one minute short at the end", 1)] {
        let root = dir("short");
        for x in &script[..2] { step(&root, &base, x, false).unwrap(); }
        let open = |r: &Path| js::parse(&read(r.join("state.json"))).unwrap().get("positions").unwrap().clone();
        let before = open(&root);
        assert!(!before.obj().is_empty());
        let turned = |c: &str| if before.get(c).is_some_and(|p| p.int("direction").unwrap() > 0) { "short" } else { "long" };      // the model says to flip all of them
        let raw = obj! {"num_turns" => 1i64, "response" => J::Obj(collect::COINS.iter().map(|c| (c.to_string(), obj! {"direction" => turned(c), "mode" => "trend", "confidence" => 3i64, "reason" => "r"})).collect()).dumps()};
        let x = &script[2];
        let (now, end, called, asked) = (x.int("now").unwrap(), x.int("end").unwrap(), Cell::new(0), Cell::new(0));
        let run = |_: &str, _: &J| -> Res<J> { Ok(raw.clone()) };
        run_cycle(now, &root, &World {
            clock: &|| { called.set(called.get() + 1); if called.get() == 1 { x.int("start").unwrap() } else { end } }, sleep: &|_| (), who: Some((77, "box".into())),
            collect: &|t| Ok(base.clone().with("asof", at_runtime::replay::iso_utc(t)).with("errors", obj! {})), judge: &|s, p| judge::coins(s, p, &run),
            bars: &|c, a, b| Ok(if b - a == MIN { fake_bars(c, a, b) } else { asked.set(asked.get() + 1); if short == 0 { vec![] } else { fake_bars(c, a, b - short * MIN) } }),      // the open to fill at does come
            funding: &|_, _, _| Ok(0.0),
        }, false).unwrap();
        let row = lines(&root.join("judgments.jsonl")).unwrap().pop().unwrap();
        assert_eq!(row.get("settle_failed").unwrap().arr().len(), before.obj().len(), "{n}");
        for (c, p) in before.obj() { assert_eq!(open(&root).get(c), Some(p), "{n}") }
        assert_eq!(asked.get(), 3 * before.obj().len(), "{n}: not dropped at once for being short one time");
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// When a cycle fails as a whole the reason is in the answer (the command ends as failed and an alert goes out); when even one works there is none.
#[test]
fn a_cycle_that_failed_whole_says_why() {
    let g = gold();
    let base = js::parse(g.get("collect").unwrap().str("snap").unwrap()).unwrap();
    let x = &g.get("script").unwrap().arr()[0];
    let all = |k: &str, v: J| { let root = dir("whole"); let r = step(&root, &base, &x.clone().with("bad_bars", J::Arr(vec![])).with("bad_entry", J::Arr(vec![])).with(k, v), false).unwrap(); std::fs::remove_dir_all(root).unwrap(); r };
    let r = all("bad_entry", J::Arr(collect::COINS.iter().map(|c| J::from(*c)).collect()));
    assert!(r.str("status").unwrap() == "failed" && r.str("error").unwrap().contains("entry open price not received") && r.str("error").unwrap().contains("ETH"), "{}", r.dumps());
    let r = all("raw", J::Null);
    assert!(r.str("status").unwrap() == "failed" && r.str("error").unwrap().contains("못 부름"), "{}", r.dumps());
    let r = all("bad_entry", J::Arr(vec!["BTC".into()]));
    assert!(r.str("status").unwrap() == "partial" && r.some("error").is_none(), "{}", r.dumps());
}

#[test]
fn a_minute_that_has_not_ended_is_not_checked() {
    let p = Pos { coin: "X".into(), dir: 1, mode: "trend".into(), confidence: 3, entry_ms: 0, entry_px: 100.0, peak_px: 100.0, trade_id: "x".into() };
    let bars = [(0, [100.0, 100.0, 100.0, 100.0, 1.0]), (MIN, [100.0, 100.0, 1.0, 1.0, 1.0])];
    assert!(settle(&p, &bars, 2 * MIN - 1).unwrap().is_ok() && settle(&p, &bars, 2 * MIN).unwrap().is_err());
}

#[test]
fn us_judgment_after_the_open_and_after_a_crash() {
    let root = dir("us_late");
    let raw = |d: &str| obj! {"num_turns" => 1i64, "response" => J::Obj(us::SYMBOLS.iter().map(|c| (c.to_string(), obj! {"direction" => d, "mode" => "trend", "confidence" => 3i64, "reason" => "r"})).collect()).dumps()};
    let asked = Cell::new(0);
    let go = |now: &str, took: i64| {
        let (now, n) = (at_runtime::replay::parse_iso(now).unwrap(), Cell::new(0));
        us::run_session(now, &root, &us::World {
            clock: &|| { n.set(n.get() + 1); now + if n.get() == 1 { 0 } else { took * 1_000_000 } }, collect: &|d| Ok(obj! {"asof" => us::closing(d).unwrap(), "session" => at_data::calendar::iso(d), "market" => obj! {}, "macro" => obj! {}, "news" => J::Arr(vec![]), "errors" => obj! {}}),
            judge: &|s| { asked.set(asked.get() + 1); us::judge_us(s, &|_, _| Ok(raw("long"))) }, bars: &|_, _, _| vec![] }).unwrap().str("status").unwrap().to_string()
    };
    let last = || lines(&root.join("judgments.jsonl")).unwrap().pop().unwrap();
    // Started one minute before the open (14:30 UTC) and taking 2 minutes, the judgement came after the open it would fill at could be seen → void
    assert_eq!(go("2027-01-07T14:29:01", 120), "failed");
    assert_eq!((last().str("cycle").unwrap(), last().get("failures").unwrap().str("SPY").unwrap()), ("2027-01-06", "late"));
    assert_eq!(go("2027-01-07T22:00:01", 100), "ok");
    // It saved only the state (the waiting decision) and died before the judgement line → that judgement is written without calling the model again
    let text = read(root.join("judgments.jsonl"));
    std::fs::write(root.join("judgments.jsonl"), format!("{}\n", text.lines().next().unwrap())).unwrap();
    let (n, st) = (asked.get(), read(root.join("state.json")));
    assert_eq!((go("2027-01-07T22:30:01", 100).as_str(), asked.get()), ("recovered", n));
    assert_eq!((last().str("for").unwrap(), last().get("decisions").unwrap().get("SPY").unwrap().str("direction").unwrap(), read(root.join("state.json")) == st), ("2027-01-08", "long", true));
    assert_eq!(go("2027-01-07T23:00:01", 100), "duplicate");
    // A cycle without daily bars does not call the model and is written as 'no data' (12-27 user decision 29)
    let now = at_runtime::replay::parse_iso("2027-01-08T22:00:01").unwrap();
    let r = us::run_session(now, &root, &us::World { clock: &|| now, collect: &|_| Ok(obj! {"bars_missing" => obj! {"TSLA" => "HTTP 500"}}), judge: &|_| panic!("the model was called"), bars: &|_, _, _| vec![] }).unwrap();
    assert!(r.str("status").unwrap() == "failed" && r.str("error").unwrap().contains("TSLA"));
    let l = last();
    assert!(l.get("failures").unwrap().str("SPY").unwrap() == "자료 없음" && l.str("error").unwrap().contains("HTTP 500") && l.get("decisions").unwrap().obj().len() == us::SYMBOLS.len() && l.get("decisions").unwrap().obj().iter().all(|d| d.1 == J::Null), "{}", l.dumps());
    std::fs::remove_dir_all(root).unwrap();
}

/// If the open passed while the data was being fetched, that judgement is late too.
#[test]
fn us_judgment_is_late_when_collecting_ran_past_the_open() {
    let root = dir("us_slow");
    let raw = obj! {"num_turns" => 1i64, "response" => J::Obj(us::SYMBOLS.iter().map(|c| (c.to_string(), obj! {"direction" => "long", "mode" => "trend", "confidence" => 3i64, "reason" => "r"})).collect()).dumps()};
    let start = at_runtime::replay::parse_iso("2027-01-07T14:29:01").unwrap();
    let t = Cell::new(start);
    let r = us::run_session(start, &root, &us::World {
        clock: &|| t.get(),
        collect: &|d| { t.set(t.get() + 120 * 1_000_000); Ok(obj! {"asof" => us::closing(d).unwrap(), "session" => at_data::calendar::iso(d), "market" => obj! {}, "macro" => obj! {}, "news" => J::Arr(vec![]), "errors" => obj! {}}) },
        judge: &|s| { t.set(t.get() + 1_000_000); us::judge_us(s, &|_, _| Ok(raw.clone())) }, bars: &|_, _, _| vec![] }).unwrap();
    assert!(r.str("status").unwrap() == "failed" && r.str("error").unwrap().contains("late"), "{}", r.dumps());
    assert_eq!(lines(&root.join("judgments.jsonl")).unwrap().pop().unwrap().get("failures").unwrap().str("SPY").unwrap(), "late");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn us_book_line_by_line() {
    let g = gold();
    let (root, want) = (dir("us"), g.get("us_book").unwrap());
    let hash = |s: &str| s.chars().enumerate().map(|(i, c)| c as i64 * (i as i64 + 3)).sum::<i64>();
    let px = |s: &str, d: i64| 50.0 + (hash(s) % 200) as f64 + ((d * (hash(s) % 13 + 3)) % 41) as f64 / 4.0;
    for x in g.get("us_script").unwrap().arr() {
        let (now, called) = (x.int("now").unwrap(), Cell::new(0));
        let has = |k: &str, c: &str| x.get(k).unwrap().arr().contains(&J::from(c));
        let run = |_: &str, _: &J| x.some("raw").map(|r| js::parse(s(r)).unwrap()).ok_or("RuntimeError('못 부름')".to_string());
        us::run_session(now, &root, &us::World {
            clock: &|| { called.set(called.get() + 1); now + if called.get() == 1 { 0 } else { x.int("took").unwrap() * 1_000_000 } },
            collect: &|d| Ok(obj! {"asof" => us::closing(d).unwrap(), "session" => at_data::calendar::iso(d), "market" => obj! {}, "macro" => obj! {}, "news" => J::Arr(vec![]), "errors" => obj! {}}),
            judge: &|s| us::judge_us(s, &run),
            bars: &|s, a, b| if has("fail", s) { vec![] } else { (a..=b).filter(|d| at_data::venue::us::is_trading_day(*d)).map(|d| {
                let (o, c, k) = (px(s, d), px(s, d + 1), if has("split", s) { 4.0 } else { 1.0 });
                (d * 86_400_000, [o / k, (o.max(c) + 0.3) / k, (o.min(c) - 0.3) / k, c / k, 1000.0 + d as f64])
            }).collect() },
        }).unwrap();
    }
    for f in ["events.jsonl", "judgments.jsonl", "state.json"] {
        for (i, (a, b)) in read(root.join(f)).split('\n').zip(want.str(f).unwrap().split('\n')).enumerate() { assert_eq!(a, b, "{f} {i}") }
        assert_eq!(read(root.join(f)).len(), want.str(f).unwrap().len());
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn dying_anywhere_loses_and_repeats_nothing() {
    let g = gold();
    let (base, script) = (js::parse(g.get("collect").unwrap().str("snap").unwrap()).unwrap(), g.get("script").unwrap().arr().to_vec());
    let whole = dir("die_a");
    for x in &script[..6] { step(&whole, &base, x, false).unwrap(); }
    let root = dir("die_b");
    for x in &script[..5] { step(&root, &base, x, false).unwrap(); }
    // A folder written up to the fifth + the journal of the sixth: whichever file and byte it died at while moving, the next run finishes with the same files
    let files = ["snapshots.jsonl", "events.jsonl", "judgments.jsonl"];
    let old: Vec<String> = files.iter().map(|f| read(root.join(f))).collect();
    let full: Vec<String> = files.iter().map(|f| read(whole.join(f))).collect();
    let journal = obj! {"files" => files.iter().zip(&old).zip(&full).map(|((f, a), b)| obj! {"name" => *f, "at" => a.len() as i64, "text" => &b[a.len()..]}).collect::<Vec<J>>(), "state" => read(whole.join("state.json"))}.dumps();
    for (k, cut) in [(0, 0), (0, 1), (0, 5000), (1, 0), (1, 77), (2, 0), (2, 300), (2, usize::MAX)] {
        for i in 0..3 {
            let n = if i < k { full[i].len() } else if i > k { old[i].len() } else { (old[i].len().saturating_add(cut)).min(full[i].len()) };
            std::fs::write(root.join(files[i]), &full[i].as_bytes()[..n]).unwrap();
        }
        std::fs::write(root.join("commit.json"), &journal).unwrap();
        assert_eq!(step(&root, &base, &script[5], false).unwrap().str("status").unwrap(), "duplicate");
        for f in files.iter().chain(&["state.json"]) { assert_eq!(read(root.join(f)), read(whole.join(f)), "{k} {cut} {f}") }
        assert!(!root.join("commit.json").exists());
    }
    // It does not append to a file that does not fit the journal, nor to an unfinished line
    std::fs::write(root.join("commit.json"), &journal).unwrap();
    std::fs::write(root.join("events.jsonl"), old[1].clone() + "{\"other\"").unwrap();
    assert!(step(&root, &base, &script[6], false).unwrap_err().contains("do not fit together"));
    std::fs::remove_file(root.join("commit.json")).unwrap();
    assert!(step(&root, &base, &script[6], false).unwrap_err().contains("has no end"));
    // If one is running it steps aside
    let l = std::fs::File::create(whole.join(".lock")).unwrap();
    l.lock().unwrap();
    assert_eq!(step(&whole, &base, &script[6], false).unwrap().dumps(), r#"{"status": "locked"}"#);
    for d in [root, whole] { std::fs::remove_dir_all(d).unwrap() }
}

#[test]
fn half_written_by_the_old_program_is_not_counted_twice() {
    // The old program wrote events → state → judgement line one by one. When a cycle that wrote only its events is run again: the exits are not written again, but their profit is added to the state
    let g = gold();
    let (base, script) = (js::parse(g.get("collect").unwrap().str("snap").unwrap()).unwrap(), g.get("script").unwrap().arr().to_vec());
    let (a, b) = (dir("half_a"), dir("half_b"));
    for x in &script[..2] { step(&a, &base, x, false).unwrap(); step(&b, &base, x, false).unwrap(); }
    let (st, jd) = (read(b.join("state.json")), read(b.join("judgments.jsonl")));
    for d in [&a, &b] { step(d, &base, &script[2], false).unwrap(); }
    std::fs::write(b.join("state.json"), st).unwrap();
    std::fs::write(b.join("judgments.jsonl"), jd).unwrap();
    step(&b, &base, &script[2], false).unwrap();
    assert_eq!(read(b.join("state.json")), read(a.join("state.json")));
    let count = |d: &Path, k: &str| lines(&d.join("events.jsonl")).unwrap().iter().filter(|r| r.str("type").unwrap() == k).count();
    for k in ["exit", "entry"] { assert_eq!(count(&a, k), count(&b, k)) }
    assert!(count(&a, "exit") > 0 && broken(&lines(&b.join("events.jsonl")).unwrap()).is_none());
    for d in [a, b] { std::fs::remove_dir_all(d).unwrap() }
}

#[test]
fn chain_and_odd_line_breaks() {
    let d = dir("chain");
    let mut t = Txn::default();
    for x in ["a\u{2028}b", "c\u{85}\u{2029}", "가"] { t.add(&d, "x.jsonl", obj! {"b" => x, "a" => 1.0}).unwrap() }
    t.commit(&d).unwrap();
    let text = read(d.join("x.jsonl"));
    assert!(text.contains("a\\u2028b") && text.contains("c\\u0085\\u2029") && text.contains('가'));      // characters that break lines are written as text
    let rows = lines(&d.join("x.jsonl")).unwrap();
    assert_eq!((rows[0].str("b").unwrap(), rows[0].str("prev").unwrap(), broken(&rows)), ("a\u{2028}b", book::GENESIS, None));
    assert_eq!(rows[0].str("hash").unwrap(), at_data::sha::sha256(format!("{}{}", book::GENESIS, "{\"a\": 1.0, \"b\": \"a\u{2028}b\"}").as_bytes()));
    let mut bad = rows.clone();
    bad[1].set("a", 2.0);
    assert_eq!(broken(&bad), Some(1));
    assert_eq!(broken(&[rows[0].clone(), rows[2].clone()]), Some(1));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn models_are_called_as_registered() {
    let d = dir("llm");
    let make = |name: &str, body: &str| { let p = d.join(name); std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap(); std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap(); p.to_str().unwrap().to_string() };
    for k in ["GEMINI_API_KEY", "GOOGLE_API_KEY", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"] { std::env::set_var(k, "k") }
    let note = |n: &str| format!("echo x >> {0}/{n}.n; env > {0}/{n}.env; pwd > {0}/{n}.pwd; ls -A | wc -l >> {0}/{n}.pwd; for a in \"$@\"; do printf '[%s]' \"$a\"; done > {0}/{n}.args", d.display());
    let schema = obj! {"type" => "가"};
    let go = |c: &str| llm::run(c, "물음 'x'\n둘", judge::MODEL, &schema);
    let file = |n: &str| read(d.join(n));
    let args = |m: &str| format!("[-p][물음 'x'\n둘][--model][{m}][--output-format][json][--tools][][--no-session-persistence][--setting-sources][][--json-schema][{{\"type\": \"\\uac00\"}}]");
    let good = r#"echo '{"subtype": "success", "is_error": false, "result": "x", "structured_output": {"가": 1}, "num_turns": 3, "usage": {"server_tool_use": {"web_search_requests": 0}}, "total_cost_usd": 0.5}'"#;
    let said = |llm: &str, more: &str| format!(r#"{{"status": "SUCCESS", "response": "{{\"\\uac00\": 1}}", "num_turns": 1, "llm": "{llm}", "raw": {{"num_turns": 3, "usage": {{"server_tool_use": {{"web_search_requests": 0}}}}, "total_cost_usd": 0.5}}{more}}}"#);
    // A claude that answers differently by model: opus's answer, sonnet's answer
    let two = |n: &str, opus: &str, sonnet: &str| make(n, &format!("case \"$4\" in claude-opus-5-6) {}; {opus};; claude-sonnet-5-5) {}; {sonnet};; esac", note(&format!("{n}_opus")), note(&format!("{n}_sonnet"))));

    // It writes a line to stderr even on success (claude 2.1.347 says it does not know the new model name) — the answer is read from stdout only
    let noisy = format!("echo '[claude-code:unrecognized_model] {{\"model\":\"claude-opus-5-6\"}}' >&2; {good}");
    assert_eq!(go(&two("ok", &noisy, good)).unwrap().dumps(), said("claude-opus-5-6", ""));
    assert_eq!(file("ok_opus.args"), args("claude-opus-5-6"));
    assert!(!file("ok_opus.env").contains("ANTHROPIC_") && file("ok_opus.pwd").ends_with("0\n") && !d.join("ok_sonnet.n").exists());

    // If it fails, Sonnet, with the reason kept
    assert_eq!(go(&two("bad", "echo '로그인 필요' >&2", good)).unwrap().dumps(), said("claude-sonnet-5-5", r#", "fallback_from": "claude-opus-5-6: RuntimeError('claude 실패: 로그인 필요')""#));
    assert_eq!((file("bad_sonnet.args"), file("bad_opus.n").lines().count()), (args("claude-sonnet-5-5"), 1));

    // An empty answer that claims success · using the web makes it two turns (the judge drops it) · the reason when both fail
    let empty = r#"echo '{"subtype": "success", "result": " "}'"#;
    let o = go(&two("web", empty, r#"echo '{"subtype": "success", "result": "글", "usage": {"server_tool_use": {"web_fetch_requests": 1}}}'"#)).unwrap();
    assert_eq!((o.int("num_turns").unwrap(), o.str("response").unwrap(), o.str("fallback_from").unwrap()), (2, "글", "claude-opus-5-6: RuntimeError('빈 응답')"));
    let none = two("none", empty, r#"echo '{"subtype": "success", "is_error": true, "result": "5시간 한도"}'"#);
    let j = judge::judge("p", &["BTC"], &|_, _| go(&none));
    assert_eq!(j.dumps(), format!(r#"{{"prompt_sha256": "{}", "raw": null, "error": "RuntimeError('claude 실패: 5시간 한도')", "decisions": {{"BTC": null}}, "failures": {{"BTC": "agy_error"}}}}"#, at_data::sha::sha256(b"p")));
    std::fs::remove_dir_all(d).unwrap();
}

/// The model that answered is recorded, not the name asked for (field name checked on 12-27 with claude 2.1.347 in operation).
#[test]
fn the_model_that_answered_is_kept() {
    let d = dir("who");
    let p = d.join("claude");
    std::fs::write(&p, "#!/bin/sh\necho '{\"subtype\": \"success\", \"is_error\": false, \"result\": \"x\", \"num_turns\": 3, \"usage\": {}, \"total_cost_usd\": 0.1, \"modelUsage\": {\"claude-sonnet-5-5\": {\"outputTokens\": 9}}}'\n").unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    let o = llm::run(p.to_str().unwrap(), "q", judge::MODEL, &obj! {"type" => "object"}).unwrap();
    assert_eq!(o.get("raw").unwrap().get("modelUsage").map(J::dumps).as_deref(), Some(r#"{"claude-sonnet-5-5": {"outputTokens": 9}}"#), "{}", o.dumps());
    std::fs::remove_dir_all(d).unwrap();
}

/// A short funding answer is not 'paid 0' but not received.
#[test]
fn a_short_funding_answer_is_not_zero() {
    let h = 3_600_000;
    let ask = |body: &str, a: i64, b: i64| at_jobs::ledger::collect::funding_sum(&|_| Ok(body.as_bytes().to_vec()), "BTC", a * h + 60_000, b * h + 60_000);
    let two = r#"[{"fundingRate":"0.0001"},{"fundingRate":"0.0002"}]"#;
    assert!((ask(two, 1, 17).unwrap() - 0.0003).abs() < 1e-12);
    assert_eq!(ask("[]", 1, 7).unwrap(), 0.0);      // six hours without a settlement
    assert_eq!(ask("[]", 1, 8).unwrap(), 0.0);      // just settled — it may not be up yet
    let near = |s: i64| at_jobs::ledger::collect::funding_sum(&|_| Ok(b"[]".to_vec()), "BTC", h + 60_000, 8 * h + s * 1000);
    assert!(near(61).unwrap_err().contains("1번") && near(59).unwrap() == 0.0);      // if it is missing after 1 minute, it is unknown (a cycle starts 2 minutes past the hour)
    assert!(ask("[]", 1, 17).unwrap_err().contains("2번") && ask(two, 1, 25).unwrap_err().contains("3번"));
    assert!(ask(r#"{"code":-1003,"msg":"Too many requests"}"#, 1, 7).unwrap_err().contains("거절"));
}

#[test]
fn us_inputs() {
    let g = gold();
    // weekly bars
    let v = g.get("weekly").unwrap().arr();
    let day = bars_of(&v[0]).last().unwrap().0 / 86_400_000;
    let chart = |rows: &[Bar], twice: bool| {
        let mut r = rows.to_vec();
        if twice { let mut x = *r.last().unwrap(); x.1[3] = -1.0; x.0 += 0; r.insert(r.len() - 1, x) }      // the day that ended comes as two rows = the later one
        r.push((r.last().unwrap().0 + 86_400_000, [1.0; 5]));      // the next day's is dropped
        let col = |i: usize| J::Arr(r.iter().map(|b| J::from(b.1[i])).collect());
        obj! {"chart" => obj! {"result" => vec![obj! {"meta" => obj! {"gmtoffset" => -18000i64}, "timestamp" => r.iter().map(|b| b.0 / 1000 + 14 * 3600 + 1800).collect::<Vec<i64>>(), "indicators" => obj! {"quote" => vec![obj! {"open" => col(0), "high" => col(1), "low" => col(2), "close" => col(3), "volume" => col(4)}]}}]}}.dumps()
    };
    let rows = bars_of(&v[0]);
    let page = |s: &str, body: &str| format!("<html><script type=\"application/json\" data-url=\"https://q/v10/finance/quoteSummary/{s}?x=1\" data-ttl=\"1\">{}</script><script type=\"application/json\" data-url=\"https://q/v10/finance/quoteSummary/{s}?modules=calendarEvents\">{}</script></html>",
        obj! {"body" => "{\"quoteSummary\":{\"result\":[{}]}}"}.dumps(), obj! {"body" => body}.dumps());
    let get = |u: &str| -> Res<Vec<u8>> {
        if u.contains("/chart/TSLA") { return Err("<HTTPError 500>".into()) }
        if u.contains("/chart/") { return Ok(chart(&rows, u.contains("SPY")).into_bytes()) }
        if u.contains("/quote/AAPL/") { return Ok(page("AAPL", "{\"quoteSummary\":{\"result\":[{\"calendarEvents\":{\"earnings\":{\"earningsDate\":[{\"raw\":1801170000},{\"raw\":1}]}}}]}}").into_bytes()) }
        if u.contains("/quote/MSFT/") { return Ok(page("MSFT", "{\"quoteSummary\":{\"result\":[{\"calendarEvents\":{\"earnings\":{\"earningsDate\":[]}}}]}}").into_bytes()) }
        if u.contains("/quote/") { return Ok(b"<html></html>".to_vec()) }
        Err("<HTTPError 403>".into())
    };
    let c = us::collect(day, &get).unwrap();
    // The closing time as New York text (winter, half day, summer)
    assert_eq!([(2026, 12, 23), (2026, 12, 24), (2026, 7, 1)].map(|(y, m, d)| us::closing(at_data::calendar::day(y, m, d)).unwrap()), ["2026-12-23T16:00:00-05:00", "2026-12-24T13:00:00-05:00", "2026-07-01T16:00:00-04:00"]);
    assert_eq!(c.str("asof").unwrap(), us::closing(day).unwrap());
    let m = |s: &str| c.get("market").unwrap().get(s).unwrap().clone();
    let want = |b: &[Bar], n: usize| J::Arr(b[b.len() - n..].iter().map(book::bar_j).collect());
    assert_eq!((m("SPY").get("bars_1d").unwrap(), m("QQQ").get("bars_1d").unwrap()), (&want(&rows, 30), &want(&rows, 30)));
    let w = bars_of(&v[1]);
    assert_eq!(*m("SPY").get("bars_1w").unwrap(), want(&w, w.len().min(12)));
    assert_eq!((m("AAPL").str("next_earnings").unwrap(), m("MSFT").get("next_earnings"), m("TSLA").get("bars_1d")), ("2027-01-28", Some(&J::Null), Some(&J::Arr(vec![]))));
    assert_eq!(c.get("macro").unwrap().get("^VIX").unwrap().arr().len(), 30);
    // Only daily bars that did not come, by name: the failed TSLA. An answer one day short (its last bar is not D) did not come either. Macro indices are only counted, because bond holidays differ
    let lost = |c: &J| c.some("bars_missing").map(|m| m.obj().iter().map(|x| x.0.clone()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(lost(&c), ["TSLA"]);
    for r in [&rows[..rows.len() - 2], &rows[rows.len() - 20..]] { assert_eq!(lost(&us::collect(day, &|u| if u.contains("/chart/TSLA") { Ok(chart(r, false).into_bytes()) } else { get(u) }).unwrap()), ["TSLA"]) }      // the bar of D is missing · only 20 bars
    assert!(us::collect(day, &|u| if u.contains("/chart/TSLA") { Ok(chart(&rows, false).into_bytes()) } else { get(u) }).unwrap().get("bars_missing").is_none());
    let first = Cell::new(true);
    assert!(us::collect(day, &|u| if u.contains("/chart/TSLA") && first.replace(false) { Err("once".into()) } else if u.contains("/chart/TSLA") { Ok(chart(&rows, false).into_bytes()) } else { get(u) }).unwrap().get("bars_missing").is_none(), "one failure does not throw the day away");
    let e = judge::sources(&c).dumps();
    assert!(!e.contains("AAPL") && !e.contains("MSFT") && !e.contains("1d") && e.contains("NVDA:earnings") && e.contains("rss:www.nasdaq.com"), "{e}");
}

#[test]
fn calendar_is_the_same_for_two_years() {
    for x in gold().get("calendar").unwrap().arr() {
        let v: Vec<Option<i64>> = x.arr().iter().map(J::i).collect();
        let d = v[0].unwrap();
        assert_eq!(at_data::venue::us::session(d).map(|(a, b)| (a / 1000, b / 1000)), v[1].zip(v[2]), "{d}");
        assert_eq!(Some(at_data::venue::us::last_done((d * 24 + 22) * 3_600_000)), v[3], "{d}");
        assert_eq!((d + 1..).find(|n| at_data::venue::us::is_trading_day(*n)), v[4], "{d}");
    }
}

#[test]
fn late_books_are_named() {
    let d = dir("watch");
    let at = |t: &str| at_runtime::replay::parse_iso(t).unwrap();
    let put = |k: &str, c: &str| { let r = d.join(k); std::fs::create_dir_all(&r).unwrap(); let mut t = Txn::default(); t.add(&r, "judgments.jsonl", obj! {"cycle" => c}).unwrap(); t.commit(&r).unwrap() };
    let v = watch::late(at("2026-12-26T04:20:00"), &d).unwrap();
    assert!(v.len() == 4 && v.iter().all(|x| x.contains("no record at all")), "{v:?}");      // a container without the folder mounted is not taken for 'fine'
    put("live_judge_sns", "2026-12-28T20:02:00+00:00");
    for (k, c) in [("live_judge", "2026-12-26T04:02:00+00:00"), ("live_judge_pos", "2026-12-26T00:02:00+00:00"), ("live_judge_us", "2026-12-24")] { put(k, c) }
    assert_eq!(watch::late(at("2026-12-26T04:11:59"), &d).unwrap(), [""; 0]);      // 10 minutes of grace
    let v = watch::late(at("2026-12-26T04:12:00"), &d).unwrap();
    assert_eq!(v, ["live_judge_pos: no cycle 12-26 04:02 UTC (last 12-26T00:02) → at-jobs ledger pos"]);
    assert!(watch::run(at("2026-12-26T04:12:00"), &d).is_err() && watch::run(at("2026-12-26T04:11:00"), &d).is_ok());
    put("live_judge_pos", "2026-12-28T20:02:00+00:00");
    put("live_judge", "2026-12-28T20:02:00+00:00");
    assert_eq!(watch::late(at("2026-12-28T22:09:00"), &d).unwrap(), [""; 0]);      // the 25th is a holiday, then a weekend — the 24th is the last
    assert_eq!(watch::late(at("2026-12-28T22:10:00"), &d).unwrap(), ["live_judge_us: no cycle 2026-12-28 (last 2026-12-24) → at-jobs ledger us"]);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn a_long_run_of_the_other_model_is_told_once_a_day() {
    let d = dir("other");
    let at = |t: &str| at_runtime::replay::parse_iso(t).unwrap();
    let put = |k: &str, h: usize, more: J| { let r = d.join(k); std::fs::create_dir_all(&r).unwrap(); let mut t = Txn::default(); t.add(&r, "judgments.jsonl", J::Obj([("at".to_string(), J::from(format!("2026-12-25T{h:02}:02:00+00:00")))].into_iter().chain(more.obj().to_vec()).collect())).unwrap(); t.commit(&r).unwrap() };
    let sonnet = |why: &str| obj! {"prompt_sha256" => "x", "raw" => obj! {"llm" => "claude", "fallback_from" => format!("claude-opus-5-6: {why}")}};
    let (told, bx) = (d.join("told"), d.join("box"));
    let go = |t: &str| watch::tell_replaced(at(t), &d, &told, &bx).unwrap();
    assert!(!go("2026-12-25T00:00:00"));      // no record
    put("live_judge", 0, sonnet("old"));
    put("live_judge_pos", 1, obj! {"prompt_sha256" => "x", "raw" => obj! {"llm" => "claude", "fallback_from" => "gemini-4-neon-high: old model"}});
    for h in [2, 4] { put("live_judge", h, sonnet("가")) }
    for h in [3, 5] { put("live_judge_sns", h, sonnet("b")) }
    put("live_judge", 6, obj! {"status" => "missed"});
    put("live_judge_us", 7, sonnet("c"));
    assert!(watch::replaced(&d).unwrap() == (5, "claude-opus-5-6: c".into()) && !go("2026-12-25T08:00:00"));
    put("live_judge_pos", 8, obj! {"prompt_sha256" => "x", "raw" => J::Null, "error" => "both failed"});
    assert_eq!([go("2026-12-25T08:05:00"), go("2026-12-25T23:59:00"), go("2026-12-26T00:01:00")], [true, false, true]);
    let l: Vec<String> = std::fs::read_dir(&bx).unwrap().map(|f| read(f.unwrap().path())).collect();
    assert!(l.len() == 2 && l.iter().all(|t| t.contains("Opus gave no answer 6 times in a row, Sonnet answered instead — last reason: both failed") && t.contains("warning")), "{l:?}");
    put("live_judge", 9, obj! {"prompt_sha256" => "x", "raw" => obj! {"llm" => "claude-opus-5-6"}});
    assert!(!go("2026-12-27T00:01:00"));
    std::fs::remove_dir_all(d).unwrap();
}

/// Recalculates the whole operating record from the saved inputs. LEDGERS = a folder with copies of {coin,pos,sns,us} and bars/{BTC,ETH,SOL}.json (1m bars) and _f.json (funding).
#[test]
#[ignore]
fn every_stored_cycle_again() {
    let root = PathBuf::from(std::env::var("LEDGERS").unwrap());
    // TWIN = an empty folder: the ledger run without putting in saved values (1m bars as fetched now, opens of the saved daily bars) is left here — to compare byte by byte with the old Python on the same input
    let twin = std::env::var("TWIN").ok().map(PathBuf::from);
    let load = |p: PathBuf| js::parse(&read(p)).unwrap();
    let minutes: Vec<(String, Vec<Bar>, Vec<(i64, f64)>)> = collect::COINS.iter().map(|c| {
        let b = load(root.join(format!("bars/{c}.json"))).arr().iter().map(|r| (r.arr()[0].i().unwrap(), std::array::from_fn(|i| r.arr()[i + 1].float().unwrap()))).collect();
        (c.to_string(), b, load(root.join(format!("bars/{c}_f.json"))).arr().iter().map(|r| (r.int("fundingTime").unwrap(), r.get("fundingRate").unwrap().float().unwrap())).collect())
    }).collect();
    let mut bad = 0;
    for name in ["coin", "pos", "sns", "us"] {
        let (src, out) = (root.join(name), twin.as_ref().map_or_else(|| dir(&format!("again_{name}")), |t| t.join(name)));
        for f in ["snapshots.jsonl", "judgments.jsonl", "events.jsonl", "attempts.jsonl"] { let r = lines(&src.join(f)).unwrap(); println!("{name} {f}: {} lines, chain {}", r.len(), broken(&r).map_or("whole".into(), |i| format!("broken at {i}"))); assert!(broken(&r).is_none()) }
        let snaps: Vec<(String, J)> = lines(&src.join("snapshots.jsonl")).unwrap().into_iter().map(|r| (r.str("cycle").unwrap().into(), r.get("snapshot").unwrap().clone())).collect();
        let (mut asked, mut odd) = (0, 0);
        let fills: Vec<(String, i64, f64)> = lines(&src.join("events.jsonl")).unwrap().iter().filter_map(|e| match (e.str("type").unwrap(), e.get("reason").and_then(J::s)) {
            ("entry", _) => { let p = e.get("position").unwrap(); Some((e.str("coin").unwrap().into(), p.int("entry_ms").unwrap(), p.num("entry_px").unwrap())) }
            ("exit", Some("signal")) => Some((e.str("coin").unwrap().into(), e.int("exit_ms").unwrap(), e.num("exit_px").unwrap())), _ => None }).collect();
        let (held, moved) = (Cell::new(0), Cell::new(0));      // lines with holdings · those among them whose present profit came out differently
        for row in lines(&src.join("judgments.jsonl")).unwrap() {
            let cycle = row.str("cycle").unwrap().to_string();
            let snap = snaps.iter().find(|s| s.0 == cycle).map(|s| s.1.clone());
            let us_of = |k: &str| row.get(k).and_then(J::s).map(|t| at_runtime::replay::parse_iso(t).unwrap());
            let now = us_of("at").unwrap();
            let n = Cell::new((0, 0));
            let run = |p: &str, _: &J| {
                n.set((n.get().0 + 1, n.get().1 + (Some(at_data::sha::sha256(p.as_bytes()).as_str()) != row.get("prompt_sha256").and_then(J::s)) as i32));
                row.some("raw").cloned().ok_or_else(|| row.str("error").unwrap().to_string())
            };
            let list = |k: &str, c: &str| row.get(k).is_some_and(|v| v.arr().contains(&J::from(c)));
            // M65: the present profit (unrealized_pct) uses the close of the minute bar that has just closed. The exchange revises that close a few seconds later, so bars fetched now cannot give it again → only that field is replaced by the saved value, and the rest must be equal
            let shown = row.get("positions_shown").filter(|_| twin.is_none());
            let judge = |s: &J, p: Option<&J>| -> Res<J> {
                if let (Some(p), Some(old)) = (p, shown) {
                    let bare = |x: &J| J::Obj(x.obj().iter().map(|(c, v)| (c.clone(), v.clone().with("unrealized_pct", J::Null))).collect());
                    assert_eq!(bare(p).dumps(), bare(old).dumps(), "{cycle}");
                    for (c, v) in old.obj() {
                        held.set(held.get() + 1);
                        let (new, was) = (p.get(c).unwrap().num("unrealized_pct").unwrap(), v.num("unrealized_pct").unwrap());
                        if new == was { continue }
                        moved.set(moved.get() + 1);
                        // The price the saved profit implies lies between that minute bar's high and low
                        let (e, d, at) = (v.num("entry_px").unwrap(), if v.str("direction").unwrap() == "long" { 1.0 } else { -1.0 }, now.div_euclid(60_000_000) * MIN - MIN);
                        let (px, b) = (e * (1.0 + d * was / 100.0), &minutes.iter().find(|m| m.0 == *c).unwrap().1);
                        let b = b[b.partition_point(|x| x.0 < at)].1;
                        assert!(b[2] - e * 0.00006 <= px && px <= b[1] + e * 0.00006, "{cycle} {c}: {px} {b:?}");
                    }
                    return judge::coins(s, Some(old), &run);
                }
                judge::coins(s, p, &run)
            };
            if name == "us" {
                // The daily bars to fill at were fetched apart, before the collection, and not saved. Yahoo still changes opens a little after the close → where it differs from the saved fill price, that open is used
                let filled = |s: &str, d: i64| fills.iter().find(|f| twin.is_none() && f.0 == s && f.1 == d).map(|f| f.2);
                us::run_session(now, &out, &us::World { clock: &|| now, collect: &|_| Ok(snap.clone().unwrap()), judge: &|s| us::judge_us(s, &run),
                    bars: &|s, a, b| bars_of(snap.as_ref().unwrap().get("market").unwrap().get(s).unwrap().get("bars_1d").unwrap()).into_iter().filter(|r| (a..=b).contains(&(r.0 / 86_400_000)))
                        .map(|mut r| { if let Some(x) = filled(s, r.0).filter(|x| at_data::calendar::iso(r.0 / 86_400_000) == cycle && *x != r.1[0]) { moved.set(moved.get() + 1); println!("  {cycle} {s}: open {} → value used for the fill {x}", r.1[0]); r.1[0] = x } r }).collect() }).unwrap();
            } else {
                let calls = Cell::new(0);
                let of = |c: &str| minutes.iter().find(|m| m.0 == c).unwrap();
                run_cycle(now, &out, &World {
                    clock: &|| { calls.set(calls.get() + 1); if calls.get() == 1 && us_of("started_at").is_some() { us_of("started_at").unwrap() } else { us_of("decided_at").unwrap_or(now) } }, sleep: &|_| (),
                    who: if twin.is_some() { Some((1, "box".into())) } else { us_of("started_at").map(|_| (row.int("pid").unwrap(), row.str("host").unwrap().into())) }, collect: &|_| Ok(snap.clone().unwrap()), judge: &judge,
                    bars: &|c, a, b| if list("settle_failed", c) || list("entry_failed", c) && b - a == MIN { Err("x".into()) } else { let v = &of(c).1; Ok(v[v.partition_point(|x| x.0 < a)..v.partition_point(|x| x.0 < b)].to_vec()) },
                    funding: &|c, a, b| Ok(of(c).2.iter().filter(|f| f.0 > a && f.0 <= b).fold(0.0, |z, f| z + f.1)),
                }, name == "pos").unwrap();
            }
            asked += n.get().0;
            odd += n.get().1;
        }
        println!("{name}: {asked} prompts made again, with another hash {odd} · of {} holding lines shown, only the P&L now differs in {}", held.get(), moved.get());
        bad += odd;
        for f in ["snapshots.jsonl", "attempts.jsonl", "events.jsonl", "judgments.jsonl", "state.json"] {
            if !src.join(f).exists() { continue }
            let (a, b) = (read(src.join(f)), read(out.join(f)));
            let (mut diff, mut first) = (0, String::new());
            let bare = |j: &mut J| if let Some(p) = j.get("positions_shown").cloned() { j.set("positions_shown", J::Obj(p.obj().iter().map(|(c, v)| (c.clone(), v.clone().with("unrealized_pct", J::Null))).collect())) };
            let strip = |l: &str| js::parse(l).map(|mut j| { j.pop("prev"); j.pop("hash"); bare(&mut j); j.dumps() }).unwrap_or_else(|_| l.into());      // one different line changes every hash after it — so contents only
            for (i, (x, y)) in a.lines().zip(b.lines()).enumerate() { if strip(x) != strip(y) { diff += 1; if diff <= 6 { first += &format!("\n  {i}\n   old {}\n   new {}", collect::cut(&strip(x), 420), collect::cut(&strip(y), 420)) } } }
            println!("{name} {f}: lines {} / {}, files the same to the byte {}, lines with another content {diff}{first}", a.lines().count(), b.lines().count(), a == b);
        }
    }
    assert!(bad == 0 || twin.is_some());
}

/// Fetches once from the real addresses into the folder LIVE (records nothing) — to compare with what the old code fetched at the same time.
#[test]
#[ignore]
fn collect_once_for_real() {
    let out = PathBuf::from(std::env::var("LIVE").unwrap());
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64;
    let us = now();
    let coin = collect::collect(us, &collect::http_get, &now).unwrap();
    std::fs::write(out.join("rs_coin.json"), coin.dumps()).unwrap();
    let sns = social::attach(coin, us, &collect::http_get, &|s| std::thread::sleep(std::time::Duration::from_secs_f64(s)), now(), &out.join("raw")).unwrap();
    std::fs::write(out.join("rs_sns.json"), sns.dumps()).unwrap();
    std::fs::write(out.join("rs_us.json"), us::collect(at_data::venue::us::last_done(us / 1000), &collect::http_get).unwrap().dumps()).unwrap();
}
