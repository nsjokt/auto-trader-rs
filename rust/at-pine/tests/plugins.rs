//! The folder `strategies/` → the generated list (at_pine::plugins): files in and out, every refusal, and that a bad file never fails the build.
use at_pine::convert::symbols;
use at_pine::plugins::{build, hash, header, Entry, Pick};
use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

/// A scratch folder with strategies/ and out/ in it, gone at the end.
struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir { let d = std::env::temp_dir().join(format!("at_plugins_{name}_{}", std::process::id())); if d.exists() { std::fs::remove_dir_all(&d).unwrap() } std::fs::create_dir_all(d.join("s/private")).unwrap(); std::fs::create_dir(d.join("out")).unwrap(); let d = Dir(d); d.rustc(YES); d }
    fn put(&self, f: &str, text: impl AsRef<[u8]>) { std::fs::write(self.0.join("s").join(f), text).unwrap() }
    fn with(&self, private: bool, rustc: &str) -> Vec<Entry> { build(&self.0.join("s"), private, &self.0.join("out"), OsStr::new(rustc), &[OsStr::new(env!("CARGO_BIN_EXE_at-pine")), OsStr::new("convert")]).unwrap() }
    /// A compiler that does what the script says (YES = accepts everything, so a test of the header does not wait for rustc).
    fn rustc(&self, script: &str) { let f = self.0.join("rustc.sh"); std::fs::write(&f, format!("#!/bin/sh\n{script}\n")).unwrap(); std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap() }
    fn go(&self) -> Vec<Entry> { self.with(true, self.0.join("rustc.sh").to_str().unwrap()) }
    fn list(&self) -> String { std::fs::read_to_string(self.0.join("out/plugins/list.rs")).unwrap() }
}
impl Drop for Dir { fn drop(&mut self) { std::fs::remove_dir_all(&self.0).unwrap() } }

const YES: &str = "while [ $# -gt 0 ]; do [ \"$1\" = -o ] && : > \"$2\"; shift; done";
const BODY: &str = "strategy('t')\nif close > open\n    strategy.entry('L', strategy.long)\n";
fn head(name: &str) -> String { format!("//@version=6\n// name: {name}\n// what: a test\n// market: spot\n// interval: 1d\n\n") }
fn good(name: &str) -> String { head(name) + BODY }
/// An indicator with the given header lines added.
fn ind(more: &str) -> String { format!("//@version=6\n// name: x\n// what: a test\n// market: perp\n// interval: 4h\n{more}\nindicator('t')\nplot(ta.rsi(close, 14), 'RSI')\n") }
fn names(l: &[Entry]) -> Vec<(&str, bool)> { l.iter().map(|x| (x.file.as_str(), x.why.is_empty())).collect() }

/// A Python file goes the way of a Pine file; the comment sign is Python's.
#[test]
fn a_python_file_is_a_strategy_file() {
    let d = Dir::new("python");
    let py = |body: &str| format!("# name: x\n# what: a test\n# market: spot\n# interval: 1d\n\n{body}\n");
    d.put("x.py", py("if close > open:\n    strategy.entry('L', strategy.long)\nelse:\n    strategy.close('L')"));
    let l = d.with(true, "rustc");
    assert_eq!(names(&l), [("x.py", true)], "{:?}", l[0].why);
    assert!(l[0].strategy && l[0].paper.is_empty() && d.list().contains("mod p_x;") && d.list().contains("file: \"x.py\""), "{}", d.list());
    for (body, want) in [("import pandas", "line 6: import pandas"), ("x = request.security('SPY', '1D', close)", "line 6: names the symbol \"SPY\""), ("x = 'BINANCE:BTCUSDT'  # any", "line 6: names the symbol"), ("indicator('t')\nplot(close, 'c')", "line 1: this is an indicator()")] {
        d.put("x.py", py(body));
        let l = d.go();
        assert!(l[0].why.iter().any(|w| w.contains(want)), "{body}: {:?}", l[0].why);
    }
    // one name, one strategy — whatever the language
    d.put("x.py", py("strategy.close('L')"));
    d.put("x.pine", good("x"));
    assert!(d.go().iter().all(|x| x.why.iter().any(|w| w.contains("another file of the same name"))));
}

/// A file for stocks can be tested, but no engine trades one.
#[test]
fn a_file_for_stocks_is_for_tests_only() {
    let d = Dir::new("stocks");
    d.put("x.pine", good("x").replace("spot", "equity"));
    d.put("y.pine", good("y"));
    let l = d.go();
    assert_eq!(names(&l), [("x.pine", true), ("y.pine", true)]);
    assert!(l[0].paper.len() == 1 && l[0].paper[0].contains("coins only") && l[1].paper.is_empty(), "{:?}", l[0].paper);
}

#[test]
fn a_file_put_in_is_in_the_list_and_one_taken_out_leaves_nothing() {
    let d = Dir::new("in_out");
    d.put("b.pine", good("b"));
    d.put("private/a.pine", good("a"));
    d.put("notes.txt", "not a strategy");
    d.put(".hidden.pine", "not a strategy either");
    let l = d.with(true, "rustc");
    assert_eq!(names(&l), [("private/a.pine", true), ("b.pine", true)], "{:?}", l.iter().map(|x| &x.why).collect::<Vec<_>>());      // by name, not by folder
    let l = d.list();
    assert!(l.contains("mod p_a;") && l.contains("p_b::Pine::new") && l.contains("name: \"b\", what: \"a test\", market: \"spot\", interval: \"1d\"") && l.contains("PRIVATE: bool = true"), "{l}");
    assert!(l.contains(&hash(good("b").as_bytes())));
    // without the private part
    assert_eq!(names(&d.with(false, "rustc")), [("b.pine", true)]);
    assert!(!d.list().contains("private/a") && d.list().contains("PRIVATE: bool = false") && !d.0.join("out/plugins/a.rs").exists());
    std::fs::remove_file(d.0.join("s/b.pine")).unwrap();
    std::fs::remove_file(d.0.join("s/private/a.pine")).unwrap();
    assert_eq!(d.go().len(), 0);
    assert!(!d.list().contains("mod ") && !d.0.join("out/plugins/b.rs").exists());
    // no folder at all
    std::fs::remove_dir_all(d.0.join("s")).unwrap();
    assert_eq!(d.go().len(), 0);
    assert!(d.list().contains("pub static BUILT: &[Plugin] = &[\n];"), "{}", d.list());
}

/// Every refusal says the line and why; the good file beside it stays usable.
#[test]
fn a_bad_file_is_refused_with_its_line_and_the_others_stay() {
    let d = Dir::new("refused");
    let edit = |a: &str, b: &str| { let g = good("x"); assert!(g.contains(a)); g.replacen(a, b, 1).into_bytes() };
    let cases: Vec<(&str, Vec<u8>, &[&str])> = vec![
        ("empty", vec![], &["line 1:", "empty file"]), ("blank lines", b"\n\r\n  \n".to_vec(), &["line 1:", "empty file"]),
        ("huge", format!("{}//{}", good("x"), "x".repeat(300_000)).into_bytes(), &["line 1:", "too large"]),
        ("not UTF-8", [good("x").as_bytes(), b"// \xff\n"].concat(), &["line 10:", "UTF-8"]),
        ("no header", BODY.into(), &["line 1: the header has no name", "the header has no what", "the header has no market", "the header has no interval"]),
        ("unknown key", edit("// what: a test", "// what: a test\n// coin: any"), &["line 4: unknown header line \"coin\""]),
        ("key in capitals", edit("// name", "// Name"), &["line 2: unknown header line \"Name\"", "has no name"]),
        ("not a pair", edit("// what: a test", "// what: a test\n// some words"), &["line 4: a header line holds one"]),
        ("twice", edit("// what: a test", "// what: a test\n// market: perp"), &["line 5: market is there twice"]),
        ("empty value", edit("a test", ""), &["line 3: what: the value is empty"]),
        ("control character", edit("a test", "a \u{1b}[31mtest"), &["line 3: what: the value is empty"]),
        ("market", edit("spot", "futures"), &["line 4: market: \"futures\"", "spot · perp · equity"]),
        ("stocks by the hour", edit("spot\n// interval: 1d", "equity\n// interval: 4h"), &["line 5: interval: \"4h\"", "daily bars only"]),
        ("interval", edit("1d", "15m"), &["line 5: interval: \"15m\"", "1h · 2h · 4h · 8h · 1d"]),
        ("name of another file", good("y").into(), &["line 2: name: \"y\"", "\"x\""]),
        ("name with a capital", edit("name: x", "name: X"), &["line 2: name: \"X\""]),
        ("symbol", edit("close >", "request.security('SPY', '1D', close) >"), &["line 8: names the symbol \"SPY\""]),
        ("converter", edit("close >", "ta.nothing(close) >"), &["line 8: unknown"]),
        ("header and converter at once", edit("spot", "x").into_iter().chain(*b"y = ta.nothing(close)\n").collect(), &["line 4:", "line 10:"]),
        ("version", edit("=6", "=4"), &["Pine v4"]),
        ("strategy with a condition", edit("// what: a test", "// what: a test\n// hold: 3"), &["line 4: a strategy() script"]),
        ("indicator without one", ind("").into(), &["line 2: this is an indicator()", "RSI"]),
        ("indicator that never closes", ind("// long: RSI<30\n").into(), &["line 6: with entries on one side only"]),
        ("indicator, no such plot", ind("// long: MACD<30\n// hold: 3\n").into(), &["line 6: no plot \"MACD\"", "RSI"]),
        ("four keys in one line", ind("// long: RSI<30   short: RSI>70   hold: 3\n").into(), &["line 6:"]),
        ("hold", ind("// long: RSI<30\n// hold: 0\n").into(), &["line 7: hold: \"0\""]),
        ("a crash of the converter", edit("close >", &format!("{}close{} >", "(".repeat(100_000), ")".repeat(100_000))), &["line 1: the converter did not survive it"]),
    ];
    d.put("ok.pine", good("ok"));
    for (what, text, want) in cases {
        d.put("x.pine", text);
        let l = d.go();
        assert_eq!(names(&l), [("ok.pine", true), ("x.pine", false)], "{what}");
        for w in want { assert!(l[1].why.iter().any(|x| x.contains(w)), "{what}: {w:?} not in {:?}", l[1].why) }
        assert!(d.list().contains("mod p_ok;") && !d.list().contains("mod p_x;"), "{what}");
    }
    // not a file that can be read
    std::fs::remove_file(d.0.join("s/x.pine")).unwrap();
    std::fs::create_dir(d.0.join("s/x.pine")).unwrap();
    std::os::unix::fs::symlink("nowhere", d.0.join("s/z.pine")).unwrap();
    let l = d.go();
    assert_eq!(names(&l), [("ok.pine", true), ("x.pine", false), ("z.pine", false)]);
    assert!(l[1..].iter().all(|x| x.why[0].contains("could not be read")), "{l:?}");
}

#[test]
fn two_files_with_one_name_are_both_refused() {
    let d = Dir::new("twice");
    d.put("x.pine", good("x"));
    d.put("private/x.pine", good("x"));
    let l = d.go();
    assert_eq!(names(&l), [("private/x.pine", false), ("x.pine", false)]);
    assert!(l[0].why == ["line 2: there is another file of the same name: x.pine"] && l[1].why == ["line 2: there is another file of the same name: private/x.pine"], "{l:?}");
    assert_eq!(names(&d.with(false, "rustc")), [("x.pine", true)]);
}

/// Converted code that does not compile (a converter mistake), or no compiler at all, is a refusal too.
#[test]
fn code_that_does_not_compile_never_reaches_the_crate() {
    let d = Dir::new("rustc");
    d.put("x.pine", good("x"));
    let why = |l: Vec<Entry>| { assert!(!d.list().contains("mod ") && d.list().contains("make: None"), "{}", d.list()); l[0].why.join(" ") };
    d.rustc(&format!("case \"$*\" in *--extern*) echo 'error[E0001]: wrong'; exit 1;; esac\n{YES}"));      // the runtime builds, the plug-in does not
    let w = why(d.go());
    assert!(w.contains("does not build") && w.contains("error[E0001]: wrong"), "{w}");
    d.rustc("exit 0");      // says yes and writes nothing
    assert!(why(d.go()).contains("the build check could not be run"));
    assert!(why(d.with(true, "/no/such/rustc")).contains("the build check could not be run"));
}

/// A byte-order mark and Windows line ends change nothing but the hash.
#[test]
fn a_file_saved_on_windows_is_the_same_strategy() {
    let d = Dir::new("windows");
    d.put("x.pine", good("x"));
    let a = d.go();
    d.put("x.pine", format!("\u{feff}{}", good("x").replace('\n', "\r\n")));
    let b = d.go();
    assert!(a[0].why.is_empty() && b[0].why.is_empty(), "{:?}", b[0].why);
    assert_eq!((&a[0].code, &a[0].head), (&b[0].code, &b[0].head));
    assert_ne!(a[0].hash, b[0].hash);
}

#[test]
fn an_edited_file_has_another_hash() {
    let (a, b) = (good("x"), good("x").replace("close > open", "close < open"));
    assert!(a != b && hash(a.as_bytes()) != hash(b.as_bytes()) && hash(a.as_bytes()) == hash(good("x").as_bytes()));
    assert_eq!(hash(b"a"), "af63dc4c8601ec8c");      // the published FNV-1a value
}

#[test]
fn the_header_is_the_comment_block_at_the_top() {
    let h = header(&ind("// long: RSI<30\n// short: RSI>70\n// exit: RSI>50\n// hold: 12\n")).unwrap();
    assert_eq!(h.pick, Pick { long: "RSI<30".into(), short: "RSI>70".into(), exit: "RSI>50".into(), hold: 12 });
    assert_eq!((h.name.as_str(), h.what.as_str(), h.market.as_str(), h.interval.as_str(), h.line, h.pick_line), ("x", "a test", "perp", "4h", 2, 6));
    // blank lines above it are fine, comments after the blank line below it are free text, a value may hold a colon
    let h = header("\n//\n// name: x\n// what: a: b\n// market: spot\n// interval: 1h\n//@version=6\n\n// license: https://example.org\n").unwrap();
    assert_eq!((h.what.as_str(), h.line), ("a: b", 3));
}

#[test]
fn symbols_written_in_a_file_are_found() {
    let lines = |s: &str| symbols("x.pine", &format!("//@version=6\nstrategy('t')\n{s}\n")).iter().map(|f| f.line).collect::<Vec<_>>();
    for s in ["x = request.security('SPY', '1D', close)", "x = request.security(symbol = \"SPY\", timeframe = '1D', expression = close)", "x = request.security(true ? 'SPY' : syminfo.tickerid, '1D', close)", "s = input.symbol('SPY')", "s = input.symbol(title = 'Pair', defval = 'SPY')",
              "s = 'BINANCE:BTCUSDT'", "s = 'ETHUSD'", "if syminfo.ticker == 'SOLUSDT.P'", "s = 'KRX:005930'"] { assert_eq!(lines(s), [3], "{s}") }
    for s in ["x = request.security(syminfo.tickerid, '1D', close)", "x = request.security('', '1D', close)", "s = input.symbol('', 'SPY')", "plot(close, 'RSI')", "plot(close, 'TP:2')", "s = 'USD'", "s = str.format_time(time, 'yyyy-MM-dd HH:mm')", "// BINANCE:BTCUSDT", "s = input.string('EMA', 'Type')", "x = f('SPY')"] { assert_eq!(lines(s), [0; 0], "{s}") }
}

/// `<name>.llm.md` = an instruction the model judges by; it goes into its own list, never among the scripts.
#[test]
fn an_instruction_file_is_listed_with_its_reasons() {
    let d = Dir::new("words");
    d.rustc(YES);
    let md = |name: &str, market: &str, tf: &str, text: &str| format!("name: {name}\nwhat: a test\nmarket: {market}\ninterval: {tf}\n\n{text}\n");
    d.put("ok.llm.md", md("ok", "perp", "4h", "Buy \"dips\".\n\nSell later."));
    d.put("private/spot.llm.md", md("spot", "spot", "1d", "x"));
    d.put("other.llm.md", md("name", "perp", "4h", "x"));
    d.put("void.llm.md", md("void", "perp", "4h", ""));
    d.put("head.llm.md", "# a title\n\nx");
    d.put("idea.idea.md", md("idea", "perp", "4h", "x"));
    assert!(d.go().is_empty(), "no script among them");
    let l = d.list();
    let row = |n: &str| l.lines().find(|x| x.contains(&format!("name: {n:?}"))).unwrap_or_else(|| panic!("{n}: {l}")).to_string();
    assert!(row("ok").contains(r#"text: "Buy \"dips\".\n\nSell later.", why: &[]"#), "{}", row("ok"));
    for (n, w) in [("spot", "judged on perp only"), ("spot", "judged on 4h only"), ("other", "differs from the file name"), ("void", "no text"), ("head", "header line")] { assert!(row(n).contains(w), "{}", row(n)) }
    assert!(l.contains("pub static WORDS: &[Words]") && l.matches("Words { file").count() == 5);
}
