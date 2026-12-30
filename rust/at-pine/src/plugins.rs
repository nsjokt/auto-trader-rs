//! The plug-in folder `strategies/` (M107 step 4): one file = one strategy, and the file is the registration. at-engines' build.rs calls `build` here.
//! A file that cannot be used never stops that build: it stays in the list as refused, with line numbers and reasons.
use crate::convert::{convert, symbols, Fail, Out};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const KEYS: [&str; 8] = ["name", "what", "market", "interval", "long", "short", "exit", "hold"];
const MARKETS: [&str; 2] = ["spot", "perp"];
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
        if o.strategy { return if *self == Pick::default() { Ok(()) } else { Err(format!("strategy() 스크립트는 자기 진입·청산을 쓴다 — {d}long·{d}short·{d}exit·{d}hold 를 뺄 것")) } }
        if self.long.is_empty() && self.short.is_empty() { return Err(format!("indicator() 다 — 어느 값을 신호로 볼지 {d}long·{d}short 로(예: 'RSI<30'). 고를 수 있는 plot: {}", o.plots.join(" · "))) }
        if self.exit.is_empty() && self.hold == 0 && (self.long.is_empty() || self.short.is_empty()) { return Err(format!("한쪽만 들어가면 닫을 때가 없다 — {d}exit 나 {d}hold 를 줄 것")) }
        let names: Vec<&str> = o.plots.iter().map(String::as_str).collect();
        [&self.long, &self.short, &self.exit].into_iter().filter(|t| !t.is_empty()).try_for_each(|t| test(&names, t).map(|_| ()))
    }
}
/// "이름" = 0 도 na 도 아님, "이름>수"·"이름<수"·"이름>이름2" = 견줌.
pub type Test = (usize, Option<(bool, Result<usize, f64>)>);
pub fn test(names: &[&str], s: &str) -> Result<Test, String> {
    let col = |n: &str| names.iter().position(|x| *x == n.trim()).ok_or_else(|| format!("plot {:?} 가 없음 — 있는 것: {}", n.trim(), names.join(" · ")));
    if let Ok(k) = col(s) { return Ok((k, None)) }      // 이름에 부등호가 든 plot
    match s.split_once(['>', '<']) { None => col(s).map(|k| (k, None)), Some((a, b)) => Ok((col(a)?, Some((s.contains('>') && !a.contains('<'), match b.trim().parse::<f64>() { Ok(x) if x.is_finite() => Err(x), _ => Ok(col(b)?) })))) }
}

/// What a file says about itself. line = where `name` is written, pick_line = the first of long·short·exit·hold (else line).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Header { pub name: String, pub what: String, pub market: String, pub interval: String, pub pick: Pick, pub line: u32, pub pick_line: u32 }
/// The header = the comment lines at the top, `key: value` each, up to the first blank line. `//@version` lines are not part of it.
pub fn header(src: &str) -> Result<Header, Vec<Fail>> {
    let (mut got, mut bad): (BTreeMap<&str, (u32, &str)>, Vec<Fail>) = (BTreeMap::new(), vec![]);
    for (n, l) in src.lines().enumerate().map(|(i, l)| (i as u32 + 1, l.trim_start_matches('\u{feff}').trim())) {
        if l.starts_with("//@") || matches!(l, "" | "//") && got.is_empty() && bad.is_empty() { continue }
        let Some(l) = l.strip_prefix("//").map(str::trim).filter(|l| !l.is_empty()) else { break };
        match l.split_once(':').map(|(k, v)| (k.trim(), v.trim())) {
            Some((k, _)) if !KEYS.contains(&k) => bad.push(Fail::new(n, format!("모르는 머리말 {k:?} — 쓰는 것: {}. 다른 설명은 머리말 다음 빈 줄 뒤에", KEYS.join(" · ")))),
            Some((k, v)) if v.is_empty() || v.contains(char::is_control) => bad.push(Fail::new(n, format!("{k}: 값이 비었거나 글자가 아닌 것이 섞임"))),
            Some((k, v)) => if let Some(old) = got.insert(k, (n, v)) { bad.push(Fail::new(n, format!("{k} 를 두 번 적음({}줄에도)", old.0))) },
            None => bad.push(Fail::new(n, "머리말은 한 줄에 `이름: 값` 하나 — 다른 설명은 머리말 다음 빈 줄 뒤에")),
        }
    }
    let text = |k: &str| got.get(k).map_or(String::new(), |x| x.1.to_string());
    let line = |k: &str| got.get(k).map(|x| x.0);
    for k in &KEYS[..4] { if line(k).is_none() { bad.push(Fail::new(1, format!("머리말에 {k} 없음 — 맨 위에 `// {k}: 값`"))) } }
    for (k, all) in [("market", &MARKETS[..]), ("interval", &INTERVALS)] { if let Some((n, v)) = got.get(k).filter(|x| !all.contains(&x.1)) { bad.push(Fail::new(*n, format!("{k}: {v:?} 는 쓸 수 없음 — {}", all.join(" · ")))) } }
    if let Some((n, v)) = got.get("name") { if !v.starts_with(|c: char| c.is_ascii_lowercase()) || !v.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') || v.len() > 40 { bad.push(Fail::new(*n, format!("name: {v:?} — 소문자로 시작하고 소문자·숫자·_ 로 40자까지"))) } }
    let hold = got.get("hold").map_or(0, |(n, v)| v.parse().ok().filter(|h| *h > 0).unwrap_or_else(|| { bad.push(Fail::new(*n, format!("hold: {v:?} — 1 이상의 봉 수"))); 0 }));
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
    say(calls(code, "entry").iter().any(|a| !(na(a[3]) && na(a[4]))), "strategy.entry 의 limit·stop — 지정가·손절가로 들어간다");
    say(!calls(code, "order").is_empty(), "strategy.order — 들고 있는 것에 더하거나 일부만 닫을 수 있다(strategy.entry·close 로 적는다)");
    say(calls(code, "close").iter().any(|a| !(na(a[1]) && whole(a[2]))), "strategy.close 의 qty·qty_percent — 일부만 닫는다");
    let exits = calls(code, "exit");
    say(exits.iter().any(|a| !(na(a[2]) && whole(a[3]))), "strategy.exit 의 qty·qty_percent — 일부만 닫는다");
    say(exits.iter().any(|a| !a[5].trim_start_matches('[').starts_with("NAN, NAN,")), "strategy.exit 의 trail_price·trail_points — 봉 안에서 따라가는 손절");
    say(code.split("pyramid: ").skip(1).any(|t| !t.split(',').next().is_some_and(|x| x.trim().parse::<f64>().is_ok_and(|n| n <= 1.0))), "strategy() 의 pyramiding — 들고 있는 것에 더 산다(1 까지만)");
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
pub fn is_pine(file: &str) -> bool { file.ends_with(".pine") }

/// Runs a program to its end or kills it after secs → (exit code, what it printed). None = killed (a crash or the time limit). Output goes through a file, so a full pipe cannot block.
pub fn run(c: &mut Command, log: &Path, secs: u64) -> Result<(Option<i32>, String), String> {
    let e = |x: std::io::Error| format!("{}: {x}", log.display());
    let f = std::fs::File::create(log).map_err(e)?;
    let mut p = c.stdin(Stdio::null()).stderr(f.try_clone().map_err(e)?).stdout(f).spawn().map_err(|x| format!("{}: {x}", c.get_program().to_string_lossy()))?;
    let t = Instant::now();
    loop {
        if let Some(s) = p.try_wait().map_err(e)? { return Ok((s.code(), String::from_utf8_lossy(&std::fs::read(log).map_err(e)?).into_owned())) }
        if t.elapsed() > Duration::from_secs(secs) { p.kill().map_err(e)?; p.wait().map_err(e)?; return Ok((None, format!("{secs}초를 넘김"))) }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn ended(code: Option<i32>) -> String { code.map_or("도중에 죽음".into(), |c| format!("종료 코드 {c}")) }

/// Header, symbols and conversion of one file. probe = a program that converts the file given as its last argument (exit 0 or 1): what crashes it must not crash the build.
fn read(file: &str, path: &Path, probe: &[&OsStr], work: &Path) -> Entry {
    let mut x = Entry { file: file.into(), name: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), ..Default::default() };
    let whole = |line, why: String| vec![Fail::new(line, why).to_string()];
    let b = match std::fs::read(path) { Ok(b) => b, Err(e) => { x.why = whole(1, format!("못 읽음: {e}")); return x } };
    x.hash = hash(&b);
    if b.iter().all(u8::is_ascii_whitespace) { x.why = whole(1, "빈 파일".into()); return x }
    if b.len() > MAX_BYTES { x.why = whole(1, format!("너무 큼: {} 바이트(많아야 {MAX_BYTES})", b.len())); return x }
    let src = match std::str::from_utf8(&b) { Ok(s) => s, Err(e) => { x.why = whole(b[..e.valid_up_to()].iter().filter(|c| **c == b'\n').count() as u32 + 1, "UTF-8 글이 아님".into()); return x } };
    let mut bad = match header(src) { Ok(h) => { x.head = h; vec![] } Err(v) => v };
    if bad.is_empty() && x.head.name != x.name { bad.push(Fail::new(x.head.line, format!("name: {:?} 이 파일 이름 {:?} 과 다름", x.head.name, x.name))) }
    bad.extend(symbols(src));
    let made = match run(Command::new(probe[0]).args(&probe[1..]).arg(path), &work.join("convert.log"), 60) {
        Ok((Some(0 | 1), _)) => {      // the probe survived on a main thread's stack; here the same work gets a far larger one
            let (text, origin) = (src.to_string(), file.to_string());
            std::thread::Builder::new().stack_size(256 << 20).spawn(move || convert(&text, &origin)).map_err(|e| format!("변환할 자리를 못 만듦: {e}")).and_then(|t| t.join().map_err(|_| "변환기가 멈춤".into())).unwrap_or_else(|e| Err(vec![Fail::new(1, e)]))
        }
        Ok((code, log)) => Err(vec![Fail::new(1, format!("변환기가 견디지 못함(괄호·조건이 너무 깊거나 변환기의 잘못): {} — {}", ended(code), log.lines().find(|l| !l.trim().is_empty()).unwrap_or("")))]),
        Err(e) => Err(vec![Fail::new(1, format!("변환을 못 돌림: {e}"))]),
    };
    match made {
        Err(v) => bad.extend(v),
        Ok(o) => { if bad.is_empty() { if let Err(e) = x.head.pick.check(&o, "") { bad.push(Fail::new(x.head.pick_line, e)) } } (x.strategy, x.paper, x.code) = (o.strategy, unfit(&o.code), o.code) }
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
        let r = base.clone().map_err(|e| format!("빌드 검사를 못 돌림: {e}")).and_then(|_| go("plugin", &out.join(format!("{}.rs", x.name)), &out.join("plugin.rmeta"), &["--extern".as_ref(), dep.as_os_str(), "-F".as_ref(), "unsafe_code".as_ref()]).map_err(|e| format!("변환한 코드가 빌드되지 않음(파일이 아니라 변환기의 잘못): {e}")));
        if let Err(e) = r { x.why = vec![Fail::new(1, e).to_string()] }
    }
}

/// The folder → `out`/plugins/: one module per usable file and list.rs, the list at-engines includes. Files are in name order. Err = the output could not be written (nothing about a strategy file is an error here).
pub fn build(dir: &Path, private: bool, out: &Path, rustc: &OsStr, probe: &[&OsStr]) -> Result<Vec<Entry>, String> {
    let out = out.join("plugins");
    let io = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    match std::fs::remove_dir_all(&out) { Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(io(&out, e)), _ => {} }      // a file taken out leaves no module behind
    std::fs::create_dir_all(&out).map_err(|e| io(&out, e))?;
    let mut l: Vec<Entry> = match files(dir, private) {
        Ok(f) => f.iter().filter(|f| is_pine(&f.0)).map(|(f, p)| read(f, p, probe, &out)).collect(),
        Err(e) => vec![Entry { why: vec![e], ..Default::default() }],
    };
    l.sort_by(|a, b| (&a.name, &a.file).cmp(&(&b.name, &b.file)));
    let twice: Vec<(usize, String)> = l.iter().enumerate().flat_map(|(i, x)| l.iter().enumerate().filter(move |(k, y)| i != *k && x.name == y.name).map(move |(_, y)| (i, Fail::new(x.head.line.max(1), format!("같은 이름의 파일이 또 있음: {}", y.file)).to_string()))).collect();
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
    write("list.rs", &format!("{mods}/// Every .pine file of the folder when this program was built, in name order.\npub static BUILT: &[Plugin] = &[\n{rows}];\n/// Was strategies/private/ read (built without AT_NO_PRIVATE)?\npub const PRIVATE: bool = {private};\n"))?;
    Ok(l)
}
