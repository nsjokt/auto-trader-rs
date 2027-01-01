//! `at-lab write` with a model put in the place of the real one: what reaches the folder, what does not, and how often it is called.
use at_jobs::{ledger::js::J, obj};
use at_lab::idea::{check, go, open, prompt, read, World};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

const OPUS: &str = "claude-opus-5-6";
const IDEA: &str = "name: dip_words\nwhat: buys a deep dip\nmarket: spot\ninterval: 4h\n\nBuy when RSI(14) falls below 30.\n\nSell when it is above 55.\n";
const GOOD: &str = "//@version=6\nstrategy(\"Dip\", default_qty_type = strategy.percent_of_equity, default_qty_value = 10)\nr = ta.rsi(close, input.int(14, \"Length\"))\nif r < 30\n    strategy.entry(\"Long\", strategy.long)\nif r > 55\n    strategy.close(\"Long\")\n";
const BAD: &str = "strategy(\"Dip\")\nx = ta.rci(close, 14)\nif x < 0\n    strategy.entry(\"Long\", strategy.long)\n";

fn answer(pine: &str, notes: Vec<&str>) -> J { obj! {"pine" => pine, "notes" => notes} }
struct Desk { d: PathBuf, now: Cell<i64>, slept: RefCell<Vec<f64>> }
impl Desk {
    /// answers = what the model gives in turn: (model that answered, text)
    fn new(name: &str, idea: &str, answers: &[(&str, String)]) -> Desk {
        let d = std::env::temp_dir().join(format!("at-lab-idea-{name}-{}", std::process::id()));
        if d.exists() { std::fs::remove_dir_all(&d).unwrap() }
        std::fs::create_dir_all(d.join("strategies/private")).unwrap();
        std::fs::write(d.join("strategies/private/dip_words.idea.md"), idea).unwrap();
        for (i, (who, a)) in answers.iter().enumerate() {
            std::fs::write(d.join(format!("a{}", i + 1)), obj! {"subtype" => "success", "is_error" => false, "result" => a.as_str(), "num_turns" => 1i64, "modelUsage" => obj! {*who => obj! {"outputTokens" => 7i64}}}.dumps()).unwrap();
        }
        std::fs::write(d.join("claude"), format!("#!/bin/sh\ncd '{}' || exit 9\necho x >> ran\nn=$(wc -l < ran | tr -d ' ')\nprintf '%s\\n' \"$@\" > \"args$n\"\ncat \"a$n\"\n", d.display())).unwrap();
        std::fs::set_permissions(d.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
        Desk { d, now: Cell::new(1_798_700_000_000 / 14_400_000 * 14_400_000 + 3_600_000 * 2), slept: RefCell::new(vec![]) }
    }
    fn go(&self) -> Result<String, String> { go(&self.d, "dip_words", &World { bin: self.d.join("claude").to_str().unwrap(), day: "2026-12-31".into(), clock: &|| self.now.get(), nap: &|s| { self.slept.borrow_mut().push(s); self.now.set(self.now.get() + (s * 1000.0) as i64) } }) }
    fn ran(&self) -> usize { std::fs::read_to_string(self.d.join("ran")).unwrap_or_default().lines().count() }
    fn pine(&self) -> Option<String> { std::fs::read_to_string(self.d.join("strategies/private/dip_words.pine")).ok() }
    fn args(&self, n: usize) -> String { std::fs::read_to_string(self.d.join(format!("args{n}"))).unwrap() }
    fn files(&self) -> Vec<(String, PathBuf)> { at_pine::plugins::files(&self.d.join("strategies"), true).unwrap() }
}
impl Drop for Desk { fn drop(&mut self) { std::fs::remove_dir_all(&self.d).ok(); } }      // a folder left in the temporary place hurts nothing

#[test]
fn one_call_makes_a_strategy_file_with_the_header_of_the_description() {
    let k = Desk::new("good", IDEA, &[(OPUS, answer(GOOD, vec!["RSI is taken\n over closes"]).dumps())]);
    assert_eq!(open(&k.d, &k.files()).unwrap(), ["strategies/private/dip_words.idea.md: no script yet — at-lab write dip_words"]);
    let said = k.go().unwrap();
    let p = k.pine().unwrap();
    assert!(p.starts_with("//@version=6\n// name: dip_words\n// what: buys a deep dip\n// market: spot\n// interval: 4h\n\n// Written from the description with content "), "{p}");
    assert!(p.contains("by claude-opus-5-6 on 2026-12-31") && p.contains("//  - RSI is taken over closes\n") && p.matches("//@version").count() == 1 && p.ends_with("strategy.close(\"Long\")\n"), "{p}");
    assert_eq!(check(&p), Ok(vec![]));
    assert!(said.contains("(1 calls)") && said.contains("RSI is taken"), "{said}");
    let a = k.args(1);
    assert!(a.contains(&format!("--model\n{OPUS}\n")) && a.contains("Buy when RSI(14) falls below 30.\n\nSell when it is above 55.") && a.contains("4h bars") && a.contains("never strategy.short") && !a.contains("was refused"), "{a}");
    assert_eq!((k.ran(), open(&k.d, &k.files()).unwrap().len()), (1, 0));
    // never over an existing script, and without asking
    assert!(k.go().unwrap_err().contains("not overwritten"));
    std::fs::write(k.d.join("strategies/private/dip_words.idea.md"), IDEA.replace("30", "25")).unwrap();
    assert!(open(&k.d, &k.files()).unwrap()[0].contains("edited after its script was written"));
    std::fs::write(k.d.join("strategies/private/dip_words.pine"), GOOD).unwrap();
    assert!(open(&k.d, &k.files()).unwrap()[0].contains("was not written from it"));
    assert_eq!(k.ran(), 1);
}
#[test]
fn no_script_is_written_beside_a_python_file_of_its_name() {
    for at in ["strategies/private/dip_words.py", "strategies/dip_words.py"] {
        let k = Desk::new("py", IDEA, &[(OPUS, answer(GOOD, vec![]).dumps())]);
        std::fs::write(k.d.join(at), "# name: dip_words\n").unwrap();
        assert!(k.go().unwrap_err().contains("not overwritten") && k.pine().is_none() && k.ran() == 0, "{at}");
        if at.contains("private") { assert!(open(&k.d, &k.files()).unwrap()[0].contains("dip_words.py was not written from it")) }
    }
}
#[test]
fn a_refused_script_goes_back_once_with_the_reasons() {
    let k = Desk::new("again", IDEA, &[(OPUS, answer(BAD, vec![]).dumps()), (OPUS, answer(GOOD, vec![]).dumps())]);
    assert!(k.go().unwrap().contains("(2 calls)"));
    let a = k.args(2);
    assert!(a.contains("was refused") && a.contains("ta.rci") && a.contains("not ported yet"), "{a}");
    assert!(k.pine().unwrap().contains("ta.rsi"));
}
#[test]
fn what_is_refused_twice_does_not_enter_the_folder() {
    let k = Desk::new("twice", IDEA, &[(OPUS, answer(BAD, vec![]).dumps()), (OPUS, answer("strategy(\"x\")\nplot(close)", vec![]).dumps()), (OPUS, answer(GOOD, vec![]).dumps())]);
    let e = k.go().unwrap_err();
    assert!(e.contains("opens no position") && e.contains("_refused.pine"), "{e}");
    assert_eq!((k.ran(), k.pine()), (2, None));
}
#[test]
fn an_answer_that_is_no_answer_writes_nothing() {
    for (n, who, text, why) in [("model", "claude-sonnet-5-5", answer(GOOD, vec![]).dumps(), "answered by"), ("empty", OPUS, String::new(), "not in the form"), ("none", OPUS, answer(" ", vec!["cannot be done"]).dumps(), "cannot be done"), ("shape", OPUS, "{\"notes\": []}".into(), "pine"), ("note", OPUS, "{\"pine\": \"x\", \"notes\": [1]}".into(), "not text")] {
        let k = Desk::new(n, IDEA, &[(who, text)]);
        let e = k.go().unwrap_err();
        assert!(e.contains(why), "{n}: {e}");
        assert_eq!((k.ran(), k.pine()), (1, None), "{n}");
        assert!(std::fs::read_dir(k.d.join("results/lab/dip_words")).unwrap().count() == 1, "{n}: the answer is kept");
    }
}
#[test]
fn a_faulty_description_is_told_without_a_call() {
    for (n, idea, why) in [("title", IDEA.replacen("name:", "# name", 1), "header line"), ("market", IDEA.replace("spot", "stocks"), "market"), ("noname", IDEA.replace("what: buys a deep dip\n", ""), "no what"), ("other", IDEA.replace("dip_words", "dip"), "differs from the file name"), ("pick", IDEA.replace("4h\n", "4h\nhold: 3\n"), "indicator()"), ("void", IDEA.split("\n\n").next().unwrap().to_string(), "no text"), ("long", format!("{IDEA}{}", "x".repeat(20_001)), "at most")] {
        let k = Desk::new(n, &idea, &[(OPUS, answer(GOOD, vec![]).dumps())]);
        let e = k.go().unwrap_err();
        assert!(e.contains(why), "{n}: {e}");
        assert_eq!(k.ran(), 0, "{n}");
    }
    let k = Desk::new("both", IDEA, &[]);
    std::fs::write(k.d.join("strategies/dip_words.idea.md"), IDEA).unwrap();
    assert!(k.go().unwrap_err().contains("keep one"));
    let w = World { bin: "/nonexistent", day: String::new(), clock: &|| 0, nap: &|_| {} };
    assert!(go(&k.d, "nothing", &w).unwrap_err().contains("no strategies/private/nothing.idea.md"));
    std::fs::write(k.d.join("strategies/private/manual.idea.md"), IDEA.replace("dip_words", "manual")).unwrap();
    assert!(go(&k.d, "manual", &w).unwrap_err().contains("already the name"));
}
#[test]
fn it_waits_while_the_ledgers_judge() {
    let k = Desk::new("quiet", IDEA, &[(OPUS, answer(GOOD, vec![]).dumps())]);
    k.now.set(k.now.get() - 3_600_000 * 2 + 5 * 60_000);      // 00:05 UTC
    k.go().unwrap();
    assert_eq!(*k.slept.borrow(), [17.0 * 60.0]);
}
/// The rules in the prompt and the checks behind it must not contradict each other.
#[test]
fn the_prompt_s_own_example_passes_and_the_market_decides_about_shorts() {
    let i = read(IDEA, "dip_words").unwrap();
    let p = prompt(&i, None);
    let ex = p.split("Example of the form of \"pine\"\n").nth(1).unwrap().split("\n\nName of the strategy").next().unwrap();
    assert_eq!(check(&at_lab::idea::file(&i, ex, &[], "2026-12-31")), Ok(vec![]));
    let day = "strategy(\"x\")\nh = request.security(syminfo.tickerid, \"D\", ta.sma(close, 5))\nif close > h\n    strategy.entry(\"L\", strategy.long)\nstrategy.exit(\"X\", \"L\", stop = strategy.position_avg_price * 0.97, limit = strategy.position_avg_price * 1.05)\n";
    assert_eq!(check(&at_lab::idea::file(&i, day, &[], "2026-12-31")), Ok(vec![]));
    let perp = prompt(&read(&IDEA.replace("spot", "perp"), "dip_words").unwrap(), None);
    assert!(perp.contains("Long and short") && !perp.contains("never strategy.short"));
    for f in ["ta.rsi", "ta.sma", "ta.atr", "math.abs", "nz"] { assert!(p.split_whitespace().any(|w| w == f), "{f}") }
    assert!(!p.contains("ta.rci"));
    assert_eq!(check(&at_lab::idea::file(&i, "strategy(\"x\", pyramiding = 3)\nif close > open\n    strategy.entry(\"L\", strategy.long)", &[], "d")).unwrap().len(), 1);
}
