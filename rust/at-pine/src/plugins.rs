//! The plug-in folder `strategies/` (M107 step 4): one file = one strategy, and the file is the registration. at-engines' build.rs calls `build` here.
//! A file that cannot be used never stops that build: it stays in the list as refused, with line numbers and reasons.
use crate::convert::{convert_as, convert_file, is_python, symbols, Fail, Out};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const KEYS: [&str; 8] = ["name", "what", "market", "interval", "long", "short", "exit", "hold"];
const MARKETS: [&str; 3] = ["spot", "perp", "equity"];
const INTERVALS: [&str; 5] = ["1h", "2h", "4h", "8h", "1d"];      // the bars at-lab reads (data.rs secs)
/// The largest script seen is well below this; TradingView itself stops earlier.
const MAX_BYTES: usize = 256 * 1024;

/// indicator() only: which plot conditions are the signal, in the words of `at-lab import`. hold = bars, 0 = none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pick { pub long: String, pub short: String, pub exit: String, pub hold: usize }
impl Pick {
    /// Do these conditions fit the converted script? dash = how the caller writes the words ("--" on a command line, "" in a header).
    pub fn check(&self, o: &Out, dash: &str) -> Result<(), String> {
        let d = dash;
        if o.strategy { return if *self == Pick::default() { Ok(()) } else { Err(format!("a strategy() script writes its own entries and exits — leave out {d}long, {d}short, {d}exit and {d}hold")) } }
        if self.long.is_empty() && self.short.is_empty() { return Err(format!("this is an indicator() — say which value is the signal with {d}long or {d}short (for example 'RSI<30'). Plots to choose from: {}", o.plots.join(" · "))) }
        if self.exit.is_empty() && self.hold == 0 && (self.long.is_empty() || self.short.is_empty()) { return Err(format!("with entries on one side only it never closes — give {d}exit or {d}hold")) }
        let names: Vec<&str> = o.plots.iter().map(String::as_str).collect();
        [&self.long, &self.short, &self.exit].into_iter().filter(|t| !t.is_empty()).try_for_each(|t| test(&names, t).map(|_| ()))
    }
}
/// "name" = neither 0 nor na, "name>number", "name<number", "name>name2" = a comparison.
pub type Test = (usize, Option<(bool, Result<usize, f64>)>);
pub fn test(names: &[&str], s: &str) -> Result<Test, String> {
    let col = |n: &str| names.iter().position(|x| *x == n.trim()).ok_or_else(|| format!("no plot {:?} — there are: {}", n.trim(), names.join(" · ")));
    if let Ok(k) = col(s) { return Ok((k, None)) }      // a plot with < or > in its name
    match s.split_once(['>', '<']) { None => col(s).map(|k| (k, None)), Some((a, b)) => Ok((col(a)?, Some((s.contains('>') && !a.contains('<'), match b.trim().parse::<f64>() { Ok(x) if x.is_finite() => Err(x), _ => Ok(col(b)?) })))) }
}

/// What a file says about itself. line = where `name` is written, pick_line = the first of long·short·exit·hold (else line).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header { pub name: String, pub what: String, pub market: String, pub interval: String, pub pick: Pick, pub line: u32, pub pick_line: u32 }
/// The header = the comment lines (`//`, in Python `#`) at the top, `key: value` each, up to the first blank line. `//@version` lines are not part of it.
pub fn header(src: &str) -> Result<Header, Vec<Fail>> {
    let (mut got, mut bad): (BTreeMap<&str, (u32, &str)>, Vec<Fail>) = (BTreeMap::new(), vec![]);
    for (n, l) in src.lines().enumerate().map(|(i, l)| (i as u32 + 1, l.trim_start_matches('\u{feff}').trim())) {
        if l.starts_with("//@") || matches!(l, "" | "//" | "#") && got.is_empty() && bad.is_empty() { continue }
        let Some(l) = l.strip_prefix("//").or(l.strip_prefix('#')).map(str::trim).filter(|l| !l.is_empty()) else { break };
        match l.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
            Some((k, _)) if !KEYS.contains(&k) => bad.push(Fail::new(n, format!("unknown header line {k:?} — known ones: {}. Other notes go below the empty line that ends the header", KEYS.join(" · ")))),
            Some((k, v)) if v.is_empty() || v.contains(char::is_control) => bad.push(Fail::new(n, format!("{k}: the value is empty or holds characters that are not text"))),
            Some((k, v)) => if let Some(old) = got.insert(k, (n, v)) { bad.push(Fail::new(n, format!("{k} is there twice (also on line {})", old.0))) },
            None => bad.push(Fail::new(n, "a header line holds one `name: value` — other notes go below the empty line that ends the header")),
        }
    }
    let text = |k: &str| got.get(k).map_or(String::new(), |x| x.1.to_string());
    let line = |k: &str| got.get(k).map(|x| x.0);
    for k in &KEYS[..4] { if line(k).is_none() { bad.push(Fail::new(1, format!("the header has no {k} — add the comment line `{k}: value` at the top"))) } }
    for (k, all) in [("market", &MARKETS[..]), ("interval", &INTERVALS)] { if let Some((n, v)) = got.get(k).filter(|x| !all.contains(&x.1)) { bad.push(Fail::new(*n, format!("{k}: {v:?} cannot be used — {}", all.join(" · ")))) } }
    if let (Some("equity"), Some((n, v))) = (got.get("market").map(|x| x.1), got.get("interval").filter(|x| x.1 != "1d")) { bad.push(Fail::new(*n, format!("interval: {v:?} cannot be used — stocks have daily bars only, 1d"))) }
    if let Some((n, v)) = got.get("name") { if !v.starts_with(|c: char| c.is_ascii_lowercase()) || !v.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') || v.len() > 40 { bad.push(Fail::new(*n, format!("name: {v:?} — starts with a small letter; small letters, digits and _, at most 40"))) } }
    let hold = got.get("hold").map_or(0, |(n, v)| v.parse().ok().filter(|h| *h > 0).unwrap_or_else(|| { bad.push(Fail::new(*n, format!("hold: {v:?} — a number of bars, 1 or more"))); 0 }));
    if !bad.is_empty() { bad.sort_by_key(|f| f.line); return Err(bad) }
    let at = line("name").unwrap_or(1);      // present — a missing name has returned above
    Ok(Header { name: text("name"), what: text("what"), market: text("market"), interval: text("interval"), pick: Pick { long: text("long"), short: text("short"), exit: text("exit"), hold }, line: at, pick_line: KEYS[4..].iter().filter_map(|k| line(k)).min().unwrap_or(at) })
}

/// One file of the folder. why = empty when it can be used; then head and code are filled. paper = what keeps a usable file from being traded (`unfit`).
#[derive(Clone, Debug, Default)]
pub struct Entry { pub file: String, pub name: String, pub hash: String, pub head: Header, pub strategy: bool, pub code: String, pub why: Vec<String>, pub paper: Vec<String> }

/// The arguments of every call `.bk.<f>(…)` in converted code.
fn calls<'a>(code: &'a str, f: &str) -> Vec<Vec<&'a str>> {
    let head = format!(".bk.{f}(");
    code.match_indices(&head).map(|(i, _)| {
        let t = &code[i + head.len()..];
        let (mut out, mut from, mut deep, mut text, mut skip) = (vec![], 0, 0, false, false);
        for (k, c) in t.char_indices() {
            if skip { skip = false; continue }
            match c {
                '\\' if text => skip = true,
                '"' => text = !text,
                _ if text => {}
                '(' | '[' | '{' => deep += 1,
                ')' if deep == 0 => { out.push(t[from..k].trim()); break }
                ')' | ']' | '}' => deep -= 1,
                ',' if deep == 0 => { out.push(t[from..k].trim()); from = k + 1 }
                _ => {}
            }
        }
        out
    }).collect()
}
/// What the converted text calls that the paper engine cannot do: it holds one whole position, entered at an open and closed whole. A call counts even if it never ran on past bars; what a script does with allowed calls shows only while it runs (broker.rs `odd`).
pub fn unfit(code: &str) -> Vec<String> {
    let (na, whole) = (|x: &str| x == "NAN", |x: &str| x == "NAN" || x.parse() == Ok(100.0));
    let mut out = vec![];
    let mut say = |yes: bool, what: &str| if yes { out.push(what.to_string()) };
    say(calls(code, "entry").iter().any(|a| !(na(a[3]) && na(a[4]))), "strategy.entry with limit or stop — enters at a limit or stop price");
    say(!calls(code, "order").is_empty(), "strategy.order — can add to what is held or close only a part (write it with strategy.entry and close)");
    say(calls(code, "close").iter().any(|a| !(na(a[1]) && whole(a[2]))), "strategy.close with qty or qty_percent — closes only a part");
    let exits = calls(code, "exit");
    say(exits.iter().any(|a| !(na(a[2]) && whole(a[3]))), "strategy.exit with qty or qty_percent — closes only a part");
    say(exits.iter().any(|a| !a[5].trim_start_matches('[').starts_with("NAN, NAN,")), "strategy.exit with trail_price or trail_points — a stop that trails inside the bar");
    say(code.split("pyramid: ").skip(1).any(|t| !t.split(',').next().is_some_and(|x| x.trim().parse::<f64>().is_ok_and(|n| n <= 1.0))), "strategy() with pyramiding — buys more of what is held (1 at most)");
    out
}

/// FNV-1a 64 of the bytes — tells an edited file from the one that was judged (not a defence against forgery).
pub fn hash(b: &[u8]) -> String { format!("{:016x}", b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| (h ^ u64::from(*x)).wrapping_mul(0x0100_0000_01b3))) }

/// Everything in the folder (and in its private/) except hidden files: (path from the folder, path). A missing folder = nothing.
pub fn files(dir: &Path, private: bool) -> Result<Vec<(String, PathBuf)>, String> {
    let mut out = vec![];
    for (d, at) in [(dir.to_path_buf(), "")].into_iter().chain(private.then(|| (dir.join("private"), "private/"))) {
        let l = match std::fs::read_dir(&d) { Ok(l) => l, Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, Err(e) => return Err(format!("{}: {e}", d.display())) };
        for e in l {
            let p = e.map_err(|e| format!("{}: {e}", d.display()))?.path();
            let n = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if !n.starts_with('.') && !(at.is_empty() && n == "private") { out.push((format!("{at}{n}"), p)) }
        }
    }
    out.sort();
    Ok(out)
}
/// A script: Pine or Python.
pub fn is_script(file: &str) -> bool { file.ends_with(".pine") || is_python(file) }
/// An instruction the model judges by (virtual ledger only) and a description it writes a script from.
pub const LLM: &str = ".llm.md";
pub const IDEA: &str = ".idea.md";
/// A longer text is not one strategy.
const MAX_WORDS: usize = 20_000;
/// A strategy in words: `key: value` lines (name, what, market, interval) up to the first empty line, below it the text → (header, text).
pub fn words(src: &str, name: &str) -> Result<(Header, String), Vec<String>> {
    let top: String = src.lines().take_while(|l| !l.trim().is_empty()).map(|l| format!("// {l}\n")).collect();
    let h = header(&top).map_err(|v| v.iter().map(|f| f.to_string()).collect::<Vec<_>>())?;
    let mut bad = vec![];
    if h.pick != Pick::default() { bad.push(Fail::new(h.pick_line, "long, short, exit and hold belong to a Pine indicator() — say in the text when it buys and sells").to_string()) }
    if h.name != name { bad.push(Fail::new(h.line, format!("name: {:?} differs from the file name {name:?}", h.name)).to_string()) }
    let text = src.lines().skip_while(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n").trim().to_string();
    if text.is_empty() { bad.push("no text — write below the empty line that ends the header when it buys and when it sells".into()) }
    if text.len() > MAX_WORDS { bad.push(format!("the text is {} bytes long (at most {MAX_WORDS})", text.len())) }
    if bad.is_empty() { Ok((h, text)) } else { Err(bad) }
}
/// One `<name>.llm.md` → a row of WORDS. Its ledger knows one market and one interval.
fn instruction(file: &str, path: &Path) -> (String, String) {
    let name = path.file_name().unwrap_or_default().to_string_lossy().trim_end_matches(LLM).to_string();
    let (h, text, hash, why) = match std::fs::read(path) {
        Err(e) => (Header::default(), String::new(), String::new(), vec![format!("could not be read: {e}")]),
        Ok(b) => match std::str::from_utf8(&b).map_err(|_| vec!["not UTF-8 text".to_string()]).and_then(|s| words(s, &name)) {
            Err(why) => (Header::default(), String::new(), hash(&b), why),
            Ok((h, t)) => { let why = [("market", &h.market, "perp"), ("interval", &h.interval, "4h")].iter().filter(|(_, v, w)| v != w).map(|(k, v, w)| format!("{k}: {v:?} — an instruction is judged on {w} only")).collect(); (h, t, hash(&b), why) }
        },
    };
    (name.clone(), format!("    Words {{ file: {file:?}, name: {name:?}, what: {:?}, hash: {hash:?}, text: {text:?}, why: &{why:?} }},\n", h.what))
}

/// Runs a program to its end or kills it after secs → (exit code, what it printed). None = killed (a crash or the time limit). Output goes through a file, so a full pipe cannot block.
pub fn run(c: &mut Command, log: &Path, secs: u64) -> Result<(Option<i32>, String), String> {
    let e = |x: std::io::Error| format!("{}: {x}", log.display());
    let f = std::fs::File::create(log).map_err(e)?;
    let mut p = c.stdin(Stdio::null()).stderr(f.try_clone().map_err(e)?).stdout(f).spawn().map_err(|x| format!("{}: {x}", c.get_program().to_string_lossy()))?;
    let t = Instant::now();
    loop {
        if let Some(s) = p.try_wait().map_err(e)? { return Ok((s.code(), String::from_utf8_lossy(&std::fs::read(log).map_err(e)?).into_owned())) }
        if t.elapsed() > Duration::from_secs(secs) { p.kill().map_err(e)?; p.wait().map_err(e)?; return Ok((None, format!("took longer than {secs} s"))) }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ended(code: Option<i32>) -> String { code.map_or("died on the way".into(), |c| format!("exit code {c}")) }

/// Header, symbols and conversion of one file. probe = a program that converts the file given as its last argument (exit 0 or 1): what crashes it must not crash the build.
fn read(file: &str, path: &Path, probe: &[&OsStr], work: &Path) -> Entry {
    let mut x = Entry { file: file.into(), name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), ..Default::default() };
    let whole = |line, why: String| vec![Fail::new(line, why).to_string()];
    let b = match std::fs::read(path) { Ok(b) => b, Err(e) => { x.why = whole(1, format!("could not be read: {e}")); return x } };
    x.hash = hash(&b);
    if b.iter().all(u8::is_ascii_whitespace) { x.why = whole(1, "empty file".into()); return x }
    if b.len() > MAX_BYTES { x.why = whole(1, format!("too large: {} bytes (at most {MAX_BYTES})", b.len())); return x }
    let src = match std::str::from_utf8(&b) { Ok(s) => s, Err(e) => { x.why = whole(b[..e.valid_up_to()].iter().filter(|c| **c == b'\n').count() as u32 + 1, "not UTF-8 text".into()); return x } };
    let mut bad = match header(src) { Ok(h) => { x.head = h; vec![] } Err(v) => v };
    if bad.is_empty() && x.head.name != x.name { bad.push(Fail::new(x.head.line, format!("name: {:?} differs from the file name {:?}", x.head.name, x.name))) }
    bad.extend(symbols(file, src));
    let made = match run(Command::new(probe[0]).args(&probe[1..]).arg(path), &work.join("convert.log"), 60) {
        Ok((Some(0 | 1), _)) => {      // the probe survived on a main thread's stack; here the same work gets a far larger one
            let (text, origin) = (src.to_string(), file.to_string());
            std::thread::Builder::new().stack_size(256 << 20).spawn(move || { let plain = convert_file(&origin, &text, &origin)?; convert_as(&origin, &text, &origin, true).map(|o| (unfit(&plain.code), o)) }).map_err(|e| format!("no room could be made for the conversion: {e}")).and_then(|t| t.join().map_err(|_| "the converter stopped".into())).unwrap_or_else(|e| Err(vec![Fail::new(1, e)]))
        }
        Ok((code, log)) => Err(vec![Fail::new(1, format!("the converter did not survive it (brackets or conditions nested too deep, or a fault of the converter): {} — {}", ended(code), log.lines().find(|l| !l.trim().is_empty()).unwrap_or("")))]),
        Err(e) => Err(vec![Fail::new(1, format!("the conversion could not be run: {e}"))]),
    };
    match made {
        Err(v) => bad.extend(v),
        Ok((unfit, o)) => { if bad.is_empty() { if let Err(e) = x.head.pick.check(&o, "") { bad.push(Fail::new(x.head.pick_line, e)) } } (x.strategy, x.paper, x.code) = (o.strategy, unfit, o.code); if x.head.market == "equity" { x.paper.push("a strategy file trades coins only, on stocks it can be tested but not traded".into()) } }
    }
    bad.sort_by_key(|f| f.line);
    x.why = bad.iter().map(|f| f.to_string()).collect();
    x
}

/// Compiles every converted file on its own first: one that rustc rejects (a converter mistake) is refused instead of breaking the crate that includes it.
fn compiles(l: &mut [Entry], out: &Path, rustc: &OsStr) {
    if l.iter().all(|x| !x.why.is_empty()) { return }
    let lib = out.join("libat_pine.rmeta");
    let go = |name: &str, src: &Path, to: &Path, more: &[&OsStr]| -> Result<(), String> {
        let (code, log) = run(Command::new(rustc).env("CARGO_MANIFEST_DIR", env!("CARGO_MANIFEST_DIR")).args(["--edition", "2021", "--crate-type", "lib", "--emit", "metadata", "-A", "warnings", "--crate-name", name, "-o"]).arg(to).args(more).arg(src), &out.join("rustc.log"), 300)?;
        if code == Some(0) && to.exists() { return Ok(()) }
        Err(format!("{} — {}", ended(code), log.lines().filter(|l| l.starts_with("error")).take(3).collect::<Vec<_>>().join(" / ")))
    };
    let base = go("at_pine", Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs")), &lib, &[]);
    let mut dep = std::ffi::OsString::from("at_pine=");
    dep.push(&lib);
    for x in l.iter_mut().filter(|x| x.why.is_empty()) {
        let r = base.clone().map_err(|e| format!("the build check could not be run: {e}")).and_then(|_| go("plugin", &out.join(format!("{}.rs", x.name)), &out.join("plugin.rmeta"), &["--extern".as_ref(), dep.as_os_str(), "-F".as_ref(), "unsafe_code".as_ref()]).map_err(|e| format!("the converted code does not build (a fault of the converter, not of the file): {e}")));
        if let Err(e) = r { x.why = vec![Fail::new(1, e).to_string()] }
    }
}

/// The folder → `out`/plugins/: one module per usable file and list.rs, the list at-engines includes. Files are in name order. Err = the output could not be written (nothing about a strategy file is an error here).
pub fn build(dir: &Path, private: bool, out: &Path, rustc: &OsStr, probe: &[&OsStr]) -> Result<Vec<Entry>, String> {
    let out = out.join("plugins");
    let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    match std::fs::remove_dir_all(&out) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(&out, e)), _ => {} }      // a file taken out leaves no module behind
    std::fs::create_dir_all(&out).map_err(|e| io(&out, e))?;
    let mut told: Vec<(String, String)> = files(dir, private).unwrap_or_default().iter().filter(|f| f.0.ends_with(LLM)).map(|(f, p)| instruction(f, p)).collect();      // a folder that cannot be read is told below
    told.sort();
    let mut l: Vec<Entry> = match files(dir, private) {
        Ok(f) => f.iter().filter(|f| is_script(&f.0)).map(|(f, p)| read(f, p, probe, &out)).collect(),
        Err(e) => vec![Entry { why: vec![e], ..Default::default() }],
    };
    l.sort_by(|a, b| (&a.name, &a.file).cmp(&(&b.name, &b.file)));
    let twice: Vec<(usize, String)> = l.iter().enumerate().flat_map(|(i, x)| l.iter().enumerate().filter(move |(k, y)| i != *k && x.name == y.name).map(move |(_, y)| (i, Fail::new(x.head.line.max(1), format!("there is another file of the same name: {}", y.file)).to_string()))).collect();
    for (i, w) in twice { l[i].why.push(w) }
    let write = |f: &str, t: &str| { let p = out.join(f); std::fs::write(&p, t).map_err(|e| io(&p, e)) };
    for x in l.iter().filter(|x| x.why.is_empty()) { write(&format!("{}.rs", x.name), &x.code)? }
    compiles(&mut l, &out, rustc);
    let mut mods = String::new();
    let mut rows = String::new();
    for x in &l {
        let ok = x.why.is_empty();
        if ok { mods += &format!("#[path = {:?}] mod p_{};\n", out.join(format!("{}.rs", x.name)), x.name) }
        let make = if ok { format!("Some(|s, tf, f| -> Box<dyn Script> {{ Box::new(p_{0}::Pine::new(s, tf, f, p_{0}::Inputs::default())) }})", x.name) } else { "None".into() };
        let (h, p) = (&x.head, &x.head.pick);
        rows += &format!("    Plugin {{ file: {:?}, name: {:?}, what: {:?}, market: {:?}, interval: {:?}, long: {:?}, short: {:?}, exit: {:?}, hold: {}, strategy: {}, line: {}, hash: {:?}, why: &{:?}, paper: &{:?}, make: {make} }},\n", x.file, x.name, h.what, h.market, h.interval, p.long, p.short, p.exit, p.hold, x.strategy, h.line.max(1), x.hash, x.why, x.paper);
    }
    write("list.rs", &format!("{mods}/// Every .pine and .py file of the folder when this program was built, in name order.\npub static BUILT: &[Plugin] = &[\n{rows}];\n/// Every .llm.md file, in name order.\npub static WORDS: &[Words] = &[\n{}];\n/// Was strategies/private/ read (built without AT_NO_PRIVATE)?\npub const PRIVATE: bool = {private};\n", told.iter().map(|t| t.1.as_str()).collect::<String>()))?;
    Ok(l)
}
