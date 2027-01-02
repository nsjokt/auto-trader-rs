//! Which checks decide (config/judge.yaml): a line put in or taken out changes the verdict and nothing that is measured, and a file that cannot be meant is refused.
use at_lab::checks::{plans, read, table, CHECKS, CLOSED};
use at_lab::judge::{verdict, Axis};
use serde_json::{json, Value};
use std::path::Path;

fn root() -> &'static Path { Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")) }
fn one(l: Value) -> Result<at_lab::checks::Plans, String> { read(&json!({"use": "mine", "sets": {"mine": l}})) }

/// The two sets of the repository. What is in use is the user's decision (2027-01-02): a change here has to be one too.
#[test]
fn the_set_in_use_is_the_one_that_was_decided() {
    let p = plans(root()).unwrap();
    assert_eq!((p.used.as_str(), p.all.len()), ("standard", 2));
    let reads = |n: &str| CHECKS.iter().filter(|c| !p.pick(Some(n)).unwrap().counts(c)).map(|c| c.name).collect::<Vec<_>>();
    assert_eq!(reads("standard"), ["regime (years)", "T1 share of the best year", "T3 losing years", "T4 worst month", "T5 losing months in a row", "placebo"]);
    assert_eq!(reads("before"), ["better than luck", "still alive"]);
    let limit = |set: &str, name: &str| { let c = CHECKS.iter().chain([&CLOSED]).find(|c| c.name == name).unwrap(); p.pick(Some(set)).unwrap().limit(c) };
    assert_eq!([limit("standard", "better than luck"), limit("standard", "still alive"), limit("standard", CLOSED.name), limit("before", CLOSED.name), limit("before", "regime (years)")], [0.99, 0.8, 0.7, 0.0, 0.7]);
    let t = table(&p);
    assert!(t.lines().count() == CHECKS.len() + 3 && t.contains("set in use: standard"), "{t}");
}

#[test]
fn a_line_decides_and_only_that() {
    let p = one(json!({"still alive": 0.9, "placebo": true, "survivorship": false})).unwrap();
    let on: Vec<&str> = CHECKS.iter().filter(|c| p.pick(None).unwrap().counts(c)).map(|c| c.name).collect();
    assert_eq!(on, ["sample", "repeatable", "no ruin", "placebo", "still alive", "look-ahead", "fill assumptions"], "those without which a verdict is worth nothing decide everywhere");
    assert_eq!(p.pick(None).unwrap().limit(&CLOSED), 0.7, "no line for the closed year: the usual limit, not none");
    // what does not decide can fail or be unknown, and the verdict is the same
    let a = |ok, counts| Axis { name: "x", value: String::new(), rule: String::new(), from: "", ok, counts };
    assert_eq!([verdict(&[a(Some(true), true), a(Some(false), false), a(None, false)]), verdict(&[a(Some(true), true), a(Some(false), true)]), verdict(&[a(Some(true), false)])], ["pass", "fail", "unknown"]);
}

#[test]
fn a_file_that_cannot_be_meant_is_refused() {
    for (l, why) in [(json!({"plasebo": true}), "no check is called plasebo"), (json!({"placebo": 0.05}), "takes true or false"), (json!({"better than luck": 99}), "from 0.5 to 0.9999"), (json!({"better than luck": "high"}), "from 0.5 to 0.9999"), (json!({"better than luck": null}), "from 0.5"),
                     (json!({"look-ahead": false, "placebo": true}), "cannot be turned off"), (json!({"the closed last year": false, "placebo": true}), "cannot be turned off"), (json!({}), "no check is on"), (json!({"placebo": false}), "no check is on"), (json!({"the closed last year": 0.7}), "no check is on"), (json!([]), "no checks")] {
        let e = one(l.clone()).unwrap_err();
        assert!(e.contains(why), "{l}: {e}");
    }
    let good = json!({"placebo": true});
    for (v, why) in [(json!({"sets": {"a": good}}), "use:"), (json!({"use": "b", "sets": {"a": good}}), "no set of checks b"), (json!({"use": "a"}), "sets:"), (json!({"use": "a", "sets": {"a": good}, "usee": 1}), "unknown key usee"), (json!({"use": "../a", "sets": {"../a": good}}), "letters, digits"), (json!(3), "not a table")] { let e = read(&v).unwrap_err(); assert!(e.contains(why), "{v}: {e}") }
    assert!(plans(Path::new("/no/such/folder")).is_err(), "no file is no empty set");
}

/// docs/JUDGING.md is what a reader believes: it names every check, no other, and says of each whether it decides in the set in use, and with which limit.
#[test]
fn the_page_on_judging_has_every_check() {
    let page = std::fs::read_to_string(root().join("docs/JUDGING.md")).unwrap();
    let plans = at_lab::checks::plans(root()).unwrap();
    let used = plans.pick(None).unwrap();
    let said: Vec<(String, String)> = page.lines().filter_map(|l| { let c: Vec<&str> = l.strip_prefix("| `")?.trim_end_matches('|').split(" | ").map(str::trim).collect(); (c.len() == 4).then(|| (c[0].trim_end_matches('`').into(), c[3].into())) }).collect();
    let table = at_lab::checks::table(&plans);
    let mut want: Vec<(String, String)> = CHECKS.iter().chain([&CLOSED]).map(|c| {
        let always = table.lines().find(|l| l.starts_with(&format!("{:<44}", c.name))).unwrap()[44..].starts_with("always");
        let word = if always { "always" } else if used.counts(c) { "yes" } else { "reading" };
        let limit = used.limit(c);
        (c.name.to_string(), if used.counts(c) && limit.is_finite() { format!("{word}, {limit:.2}") } else { word.into() })
    }).collect();
    let mut said = said;
    said.sort();
    want.sort();
    assert_eq!(said, want);
}
