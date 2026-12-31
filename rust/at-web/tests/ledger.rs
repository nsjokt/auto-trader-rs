//! Reading the text of the ledger, and counting the 'numbers in the reason'.
mod common;
use at_web::calc::reasons::{by_reason, missing};
use at_web::ledger::{at_z, first, lines, meta, side};
use common::*;
use serde_json::{json, Value};

#[test]
fn metadata_in_either_spelling() {
    let py = |s: &str| meta(&json!(s));
    assert_eq!(py("{'a': None, 'b': True, 'c': False, 'd': [1, -2.5, 1e-05], 'e': (1, 'x'), 'f': {'g': {}}, 'h': [], 'i': (3,)}"), json!({"a": null, "b": true, "c": false, "d": [1, -2.5, 1e-05], "e": [1, "x"], "f": {"g": {}}, "h": [], "i": [3]}));
    assert_eq!(py(r#"{"a": 'it"s', 'b': "it's", 'c': 'a\'b\\\n\t\r', 'd': '\xa0\u2212\U0001f600', '한글': '값', 1: 2}"#), json!({"a": "it\"s", "b": "it's", "c": "a'b\\\n\t\r", "d": "\u{a0}\u{2212}\u{1f600}", "한글": "값", "1": 2}));
    assert_eq!(py("  { 'a' : 1 , }  "), json!({"a": 1}));
    assert_eq!(py("{\"a\": null, \"b\": [true]}"), json!({"a": null, "b": [true]}));
    assert_eq!(py(""), json!({}));
    let lost = json!({"reason": "could not read the record", "error": "could not read the record"});      // written but unreadable is not the same as empty
    for bad in ["x", "[1]", "3", "{'a': datetime.datetime(2026, 1, 1)}", "{'a': nan}", "{'a': 1", "{'a' 1}", "{'a': 1 'b': 2}", "{'a': 1} x", "{'a': 'b}", "{'a': [1 2]}", "{'a': '\\q'}", "{'a': '\\xzz'}", "{'a': '\\x1", "{None: 1}", "{'a': }", "{,}", "{'a': --1}"] { assert_eq!(py(bad), lost, "{bad}"); }
    assert_eq!(py(&format!("{{'a': {}{}}}", "[".repeat(100_000), "]".repeat(100_000))), lost);      // deep nesting does not overflow the stack
    assert_eq!(meta(&Value::Null), json!({}));
    let v = json!({"a'b\\\n": [null, true, 1.5, "\"x\""], "c": {"d": -3}});
    assert_eq!(py(&at_runtime::ledger::py_repr(&v)), v);      // exactly the text the trading program writes
}

#[test]
fn small_readers() {
    let s = |v: Value| side(&v, "side", "direction");
    assert_eq!([s(json!({"side": "LONG"})), s(json!({"direction": "sell"})), s(json!({"side": "Buy", "direction": "short"})), s(json!({"side": "short"})), s(json!({}))], ["long", "short", "long", "short", "?"]);
    assert_eq!([at_z(&json!("2026-12-24 01:02:03.4567")), at_z(&json!("2026-12-24T01:02:03")), at_z(&json!("")), at_z(&Value::Null)], [json!("2026-12-24T01:02:03Z"), json!("2026-12-24T01:02:03Z"), Value::Null, Value::Null]);
    let m = json!({"a": 0, "b": "", "c": null, "d": 5});
    assert_eq!((first(&m, &["a", "b", "c", "d"]), first(&m, &["a", "z"])), (&json!(5), &Value::Null));
    let d = Tmp::new();
    d.put("a", "{\"x\":1}\n\n{\"x\":2}\n{\"x\":");
    assert_eq!(lines(&d.0.join("a")).unwrap(), [json!({"x": 1}), json!({"x": 2})]);      // a last line still being written
    d.put("a", "{\"x\":1}\n{\"x\":\n");
    assert_eq!(lines(&d.0.join("a")).unwrap_err(), "a: line 2 is broken");
    d.put("a", "{\"x\":\n{\"x\":1}");
    assert!(lines(&d.0.join("a")).is_err());
    assert_eq!(lines(&d.0.join("none")).unwrap(), Vec::<Value>::new());
}

#[test]
fn numbers_in_a_reason() {
    let m = |why: &str, pool: &[f64]| missing(why, pool, &[]);
    let none: [&str; 0] = [];
    // The same value as far as the digits written go
    assert_eq!(m("1440 1450 50.0K $1,234.5 0.3% -8%", &[-0.08, 0.003, 1234.46, 1435.0, 49_960.0]), ["1450"]);
    assert_eq!(m("50.0K 1.48", &[1.486, 49_940.0]), ["50.0", "1.48"]);
    assert_eq!(m("51M 6B 9e3 9.5e3", &[9400.0, 51e6, 6.4e9]), ["9.5e3"]);
    // Units are changed only for input values. Values computed from bars match only as they are
    assert_eq!((missing("5", &[], &[5000.0]), missing("5", &[], &[5.4]), missing("5", &[0.05], &[])), (vec!["5".into()], vec![], vec![]));
    assert_eq!(m("sma20 x_5 v1.5 4h 24h 72 7-day (12)", &[]), none);      // numbers stuck to words, and those the wording itself uses
    assert_eq!(m("range 88-99, a-55 +66 1.2.3", &[]), ["88", "99,", "55", "+66", "1.2"]);
    // dates and times are not numbers
    assert_eq!(m("2026-12-25 2026-12 2026-12-25일 2026-12-25T01:02:03.5+00:00 2026-12-25T01:02Z 1999-01-31T23:59-0530", &[]), none);
    assert_eq!(m("2026-13-01 12026-12-25 2026-12-251 2026-12-25T01:02:03+15:00", &[]), ["2026", "13", "12026", "25", "-251", "+15", "00"]);
    assert_eq!(m("한글88 88한글", &[]), ["88", "88"]);
}
#[test]
fn reasons_against_their_own_cycle() {
    let snap = |c: &str, fng: i64| json!({"cycle": c, "snapshot": {"fng": fng, "note": "funding 0.013%", "flag": true, "market": {"BTC": {"bars_4h": [[0, 100.0, 0, 0, 110.0], [0, 110.0, 0, 0, 200.0]], "bars_1d": []}}}});
    let j = |c: &str, coin: &str, why: &str| json!({"cycle": c, "positions_shown": {"BTC": {"entry": 777}}, "decisions": {coin: {"reason": why}, "X": null, "Y": {"reason": ""}}});
    let got = by_reason(&[snap("2026-12-02", 23), snap("2026-12-03", 55), snap("2026-11-01", 1)], &[
        j("2026-12-02", "BTC", "fear 23, 777, 0.013"), j("2026-12-03", "BTC", "fear 23"), j("2026-11-01", "BTC", "old"), j("2026-12-09", "BTC", "no snapshot"),
        j("2026-12-02", "BTC", "10% 81.8% 204 194 210 190 206 208"),      // change per bar +10 % and +81.8 %, against a past close +81.8 %, ±2, 3, 5 % of 200
        j("2026-12-02", "ETH", "204")], "2026-12-01");
    assert_eq!(Value::Object(got), json!({"fear 23, 777, 0.013": [], "fear 23": ["23"], "10% 81.8% 204 194 210 190 206 208": ["208"], "204": ["204"]}));
}
