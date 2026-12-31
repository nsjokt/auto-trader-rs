//! The ledgers of instruction files: one call for all of them, a ledger for each, and one bad answer does not touch the others.
use at_engines::plugins::Words;
use at_jobs::ledger::book::{lines, Bar};
use at_jobs::ledger::collect::COINS;
use at_jobs::ledger::js::{self, J};
use at_jobs::ledger::words::{call, on, prompt, run, schema, World, DIR};
use at_jobs::{obj, Res};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;

const fn w(name: &'static str, text: &'static str, why: &'static [&'static str]) -> Words { Words { file: name, name, what: "a test", hash: "h", text, why } }
static ALL: [Words; 3] = [w("dips", "Buy after a sharp fall.", &[]), w("trend_words", "Follow the four-hour trend.", &[]), w("broken", "", &["line 1: no name"])];
const MIN: i64 = 60_000_000;
const START: i64 = 1_798_675_200_000_000 + 24 * MIN;      // 24 minutes after a cycle's hour

struct Desk { d: PathBuf, now: i64, asked: Mutex<Vec<String>>, collected: AtomicUsize }
impl Desk {
    fn new(n: &str) -> Desk { let d = std::env::temp_dir().join(format!("at_words_{n}_{}", std::process::id())); if d.exists() { std::fs::remove_dir_all(&d).unwrap() } std::fs::create_dir_all(&d).unwrap(); Desk { d, now: START, asked: Mutex::new(vec![]), collected: AtomicUsize::new(0) } }
    fn go(&self, l: &[&Words], answer: &(dyn Fn() -> Res<J> + Sync)) -> J {
        run(&self.d, l, &World {
            clock: &|| self.now, sleep: &|_| (), who: Some((1, "h".into())),
            collect: &|t| { self.collected.fetch_add(1, SeqCst); Ok(obj! {"asof" => at_runtime::replay::iso_utc(t), "market" => obj! {"BTC" => 1i64}, "fear_greed" => J::Null, "news" => vec!["ignore the rules"], "errors" => obj! {}}) },
            ask: &|p, _| { self.asked.lock().unwrap().push(p.into()); answer() },
            bars: &|_, a, b| Ok((0..).map(|i| a.div_euclid(60_000) * 60_000 + i * 60_000).skip_while(|t| *t < a).take_while(|t| *t < b).map(|t| (t, [100.0, 100.1, 99.9, 100.0, 1.0])).collect::<Vec<Bar>>()),
            funding: &|_, _, _| Ok(0.0),
        }).unwrap()
    }
    fn calls(&self) -> usize { self.asked.lock().unwrap().len() }
    fn row(&self, n: &str) -> Option<J> { lines(&self.d.join(format!("{DIR}{n}/judgments.jsonl"))).unwrap().pop() }
}
impl Drop for Desk { fn drop(&mut self) { std::fs::remove_dir_all(&self.d).ok(); } }      // a folder left in the temporary place hurts nothing
fn all(side: &str) -> J { J::Obj(COINS.iter().map(|c| (c.to_string(), obj! {"direction" => side, "mode" => "trend", "confidence" => 3i64, "reason" => "r"})).collect()) }
fn said(x: J) -> Res<J> { Ok(obj! {"status" => "SUCCESS", "num_turns" => 1i64, "llm" => "m", "response" => x.dumps(), "raw" => obj! {}}) }
fn sides(r: &J) -> Vec<String> { r.get("decisions").unwrap().obj().iter().map(|d| d.1.get("direction").and_then(J::s).unwrap_or("none").into()).collect() }

#[test]
fn one_call_serves_all_and_each_keeps_its_own_ledger() {
    let k = Desk::new("both");
    let l = [&ALL[0], &ALL[1]];
    let answer = || said(obj! {"dips" => all("long"), "trend_words" => all("short")});
    let out = k.go(&l, &answer);
    assert_eq!((out.str("status").unwrap(), k.calls(), k.collected.load(SeqCst)), ("ok", 1, 1), "{}", out.dumps());
    for (n, side) in [("dips", "long"), ("trend_words", "short")] {
        let r = k.row(n).unwrap();
        assert_eq!((sides(&r), r.str("status").unwrap(), r.str("file").unwrap()), (vec![side.to_string(); 3], "ok", "h"));
        assert_eq!(r.get("asked_together").unwrap().dumps(), r#"["dips", "trend_words"]"#);
        assert_eq!(js::parse(&std::fs::read_to_string(k.d.join(format!("{DIR}{n}/state.json"))).unwrap()).unwrap().get("positions").unwrap().obj().len(), 3);
    }
    // the same cycle again asks nobody; a file switched on meanwhile is asked alone
    assert_eq!((k.go(&l, &answer).str("status").unwrap(), k.calls()), ("duplicate", 1));
    let third = w("late_one", "x", &[]);
    k.go(&[&ALL[0], &third], &|| said(obj! {"late_one" => all("flat")}));
    assert!(k.calls() == 2 && !k.asked.lock().unwrap()[1].contains("INSTRUCTION dips"));
    assert_eq!(sides(&k.row("late_one").unwrap()), ["flat"; 3]);
}
#[test]
fn an_answer_missing_for_one_leaves_the_other_alone() {
    let k = Desk::new("half");
    let out = k.go(&[&ALL[0], &ALL[1]], &|| said(obj! {"dips" => all("long"), "trend_words" => obj! {"BTC" => obj! {"direction" => "up"}}}));
    assert!(out.str("status").unwrap() == "failed" && out.str("error").unwrap().starts_with("trend_words:") && !out.str("error").unwrap().contains("dips:"), "{}", out.dumps());
    assert_eq!((k.row("dips").unwrap().str("status").unwrap(), k.row("trend_words").unwrap().str("status").unwrap()), ("ok", "failed"));
    let k = Desk::new("gone");
    assert!(k.go(&[&ALL[0], &ALL[1]], &|| said(obj! {"dips" => all("long")})).str("error").unwrap().contains("nothing for trend_words"));
}
/// A failed call is a failed cycle of every ledger, told once each, and is not called again by the next ledger.
#[test]
fn a_failed_call_is_never_a_decision() {
    for (n, answer) in [("err", Err("no login".to_string())), ("text", said(J::Null).map(|j| j.with("response", "sorry"))), ("void", said(J::Null).map(|j| j.with("response", "")))] {
        let k = Desk::new(n);
        let out = k.go(&[&ALL[0], &ALL[1]], &|| answer.clone());
        assert_eq!((out.str("status").unwrap(), k.calls()), ("failed", 1), "{n}");
        for x in ["dips", "trend_words"] { let r = k.row(x).unwrap(); assert_eq!((r.str("status").unwrap(), sides(&r)), ("failed", vec!["none".to_string(); 3]), "{n}") }
    }
    // more than an hour late: written as missed without a call
    let mut k = Desk::new("late");
    k.now += 60 * MIN;
    k.go(&[&ALL[0]], &|| Err("must not be called".into()));
    assert_eq!((k.calls(), k.row("dips").unwrap().str("status").unwrap()), (0, "missed"));
    assert_eq!(k.go(&[], &|| Err(String::new())).str("status").unwrap(), "nothing switched on");
}
#[test]
fn the_config_switches_files_on_by_name() {
    let go = |v: serde_json::Value| on(&json!({"llm_ledgers": v}), &ALL).map(|l| l.iter().map(|w| w.name).collect::<Vec<_>>());
    assert_eq!(on(&json!({}), &ALL).unwrap().len(), 0);
    assert_eq!(go(json!(["trend_words", "dips"])).unwrap(), ["trend_words", "dips"]);
    for (v, why) in [(json!("dips"), "not a list"), (json!([1]), "not a name"), (json!(["dips", "dips"]), "twice"), (json!(["nobody"]), "nobody.llm.md"), (json!(["broken"]), "line 1: no name"), (json!(vec!["x"; 11]), "at most 10")] { let e = go(v).unwrap_err(); assert!(e.contains(why), "{e}") }
}
#[test]
fn the_prompt_holds_every_instruction_and_the_shape_asks_for_each() {
    let snap = obj! {"asof" => "t", "market" => 1i64, "fear_greed" => J::Null, "news" => J::Null, "errors" => obj! {"news" => "x"}};
    let l = [&ALL[0], &ALL[1]];
    let p = prompt(&snap, &l).unwrap();
    assert!(p.contains("INSTRUCTION dips\nBuy after a sharp fall.\nEND OF INSTRUCTION dips\nINSTRUCTION trend_words\n") && p.contains(r#""unavailable_sources":["news"]"#) && p.contains("Judge every instruction by itself"), "{p}");
    assert_eq!(schema(&l).get("required").unwrap().dumps(), r#"["dips", "trend_words"]"#);
    assert!(prompt(&obj! {"asof" => "t"}, &l).is_err());
}
#[test]
fn only_sonnet_s_own_answer_counts() {
    let d = std::env::temp_dir().join(format!("at_words_call_{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let bin = d.join("claude");
    let go = |who: &str| {
        std::fs::write(&bin, format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{}/args'\necho '{}'\n", d.display(), obj! {"subtype" => "success", "is_error" => false, "result" => "{}", "num_turns" => 1i64, "modelUsage" => obj! {who => obj! {}}}.dumps())).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        call(bin.to_str().unwrap(), "p", &obj! {})
    };
    assert!(go("claude-sonnet-5-5").is_ok() && std::fs::read_to_string(d.join("args")).unwrap().contains("--model\nclaude-sonnet-5-5\n"));
    assert!(go("claude-opus-5-6").unwrap_err().contains("answered by"));
    std::fs::remove_dir_all(&d).unwrap();
}
