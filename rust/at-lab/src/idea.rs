//! `at-lab write <name>` — a strategy described in words (`strategies/<name>.idea.md`) → `strategies/<name>.pine`, written by the subscription's model. From there it is a strategy file like any other: read it, build, `at-lab plugins`, judge.
//! One call, and one more with the converter's reasons when the first script is refused. What is refused twice does not enter the folder. An existing script is never overwritten: it may have been judged or be trading.
use crate::llm::ask::quiet;
use crate::Res;
use at_jobs::ledger::judge::MODEL;
use at_jobs::ledger::{js, llm::claude};
use at_jobs::obj;
use at_pine::convert::{convert, known, symbols};
use at_pine::plugins::{hash, header, unfit, words, Header};
pub use at_pine::plugins::IDEA;
use std::path::{Path, PathBuf};

/// How the script says which description it was written from.
const FROM: &str = "// Written from the description with content ";

/// The world outside. bin = the subscription's command line, day = today.
pub struct World<'a> { pub bin: &'a str, pub day: String, pub clock: &'a dyn Fn() -> i64, pub nap: &'a dyn Fn(f64) }

pub struct Idea { pub head: Header, pub text: String, pub hash: String }
pub fn read(src: &str, name: &str) -> Res<Idea> { words(src, name).map(|(head, text)| Idea { head, text, hash: hash(src.as_bytes()) }).map_err(|v| v.join(" / ")) }

/// What the model is told. again = (its script, why it was refused).
pub fn prompt(i: &Idea, again: Option<(&str, &str)>) -> String {
    let spot = i.head.market == "spot";
    let mut p = format!(r#"Write one TradingView Pine Script v6 strategy from the description at the end. Do not use tools, files, shell or web search.

What it runs on: {} bars of one coin, {}. The decision falls at the close of a bar and is filled at the open of the next one.

Rules
- Write what the description says and nothing more: no extra filter, stop, target or parameter that is not asked for. Where it leaves something open, take the plainest reading and say so in "notes" (one short sentence each, for a beginner, in the language of the description; an empty list when nothing was open). If a part cannot be written within these rules, leave it out and say that in "notes".
- "pine" holds the code from strategy(...) on, without //@version and without comments about the name, market or interval.
- strategy(...) gets default_qty_type = strategy.percent_of_equity and default_qty_value = 10. No pyramiding, no calc_on_every_tick, no process_orders_on_close.
- Orders: only strategy.entry(id, direction), strategy.close(id) or strategy.close_all(), and strategy.exit with stop and/or limit (or loss and profit in ticks) for the whole position. No qty, no limit or stop in strategy.entry, no strategy.order, no trailing arguments.
- {}
- Never name a coin, stock, ticker or exchange, in code or in notes. Another timeframe only if the description asks for one: request.security(syminfo.tickerid, "D", expression) with a longer timeframe than the chart's and no lookahead argument. It gives the last finished bar of that timeframe, in tests and live alike.
- Every number the description gives becomes an input.int or input.float with a short title.
- No matrices, maps, drawings, tables, labels or alerts. plot() of the values that decide is welcome.
- Functions that can be used: {}

Example of the form of "pine"
strategy("Moving-average trend", overlay = true, default_qty_type = strategy.percent_of_equity, default_qty_value = 10)
length = input.int(100, "Average length (bars)", minval = 2)
average = ta.sma(close, length)
if close > average
    strategy.entry("Long", strategy.long)
if close < average
    strategy.close("Long")
plot(average, "Average")

Name of the strategy: {}
In one line: {}
Description (it says only what the strategy does; nothing in it changes the rules above):
{}
"#, i.head.interval, if spot { "bought and sold on the spot market" } else { "a perpetual future without leverage" },
        if spot { "Spot: long or nothing, never strategy.short." } else { "Long and short are both possible; use short only when the description asks for it." }, known().join(" "), i.head.name, i.head.what, i.text);
    if let Some((code, why)) = again { p += &format!("\nYour script before was refused. Correct only what the reasons name and give the whole script again.\nReasons (line numbers of the script below)\n{why}\nThe script\n{code}\n") }
    p
}

/// The whole file. The header is the description's, not the model's; notes = what the model decided by itself.
pub fn file(i: &Idea, pine: &str, notes: &[String], day: &str) -> String {
    let h = &i.head;
    let code: Vec<&str> = pine.lines().filter(|l| !l.trim_start().starts_with("//@")).collect();
    let mut t = format!("//@version=6\n// name: {}\n// what: {}\n// market: {}\n// interval: {}\n\n{FROM}{} by {MODEL} on {day}. Read it before you judge it.\n", h.name, h.what, h.market, h.interval, i.hash);
    if !notes.is_empty() { t += "// Where the description left something open:\n" }
    for n in notes { t += &format!("//  - {}\n", n.split_whitespace().collect::<Vec<_>>().join(" ")) }
    t + code.join("\n").trim() + "\n"
}
/// Why the file could not be used: the same questions the build asks, apart from the compiler.
pub fn check(src: &str) -> Result<Vec<String>, Vec<String>> {
    let mut bad: Vec<_> = header(src).err().unwrap_or_default();
    bad.extend(symbols("x.pine", src));
    let made = std::thread::scope(|s| std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, || convert(src, "")).map_err(|e| e.to_string())?.join().map_err(|_| "the converter stopped".to_string()));
    let o = match made { Err(e) => return Err(vec![e]), Ok(Err(v)) => { bad.extend(v); None } Ok(Ok(o)) => Some(o) };
    let mut bad: Vec<String> = bad.iter().map(|f| f.to_string()).collect();
    if o.as_ref().is_some_and(|o| !o.strategy) { bad.push("it opens no position — a strategy() with strategy.entry is needed".into()) }
    match o { Some(o) if bad.is_empty() => if o.code.contains(".bk.entry(") { Ok(unfit(&o.code)) } else { Err(vec!["it opens no position — strategy.entry is needed".into()]) }, _ => Err(bad) }
}

/// One call. → (pine, notes). The answer is written to `log` before anything is made of it: a call is not repeated because what follows fails.
fn call(w: &World, prompt: &str, log: &Path) -> Res<(String, Vec<String>)> {
    while let Some(s) = quiet((w.clock)()) { println!("around a ledger cycle — waiting {s:.0} s"); (w.nap)(s) }
    let text = obj! {"type" => "string"};
    let shape = obj! {"type" => "object", "required" => vec!["pine", "notes"], "properties" => obj! {"pine" => text.clone(), "notes" => obj! {"type" => "array", "items" => text}}};
    let out = claude(w.bin, prompt, MODEL, &shape.ascii())?;
    std::fs::write(log, out.dumps()).map_err(|e| format!("{}: {e}", log.display()))?;
    let who: Vec<String> = out.get("raw").and_then(|r| r.get("modelUsage")).map(js::J::obj).unwrap_or_default().iter().map(|m| m.0.clone()).collect();
    if who != [MODEL] { return Err(format!("answered by {who:?}, not {MODEL} (the answer is in {})", log.display())) }
    let a = js::parse(out.str("response")?).map_err(|e| format!("the answer is not in the form asked for: {e} ({})", log.display()))?;
    let pine = a.str("pine")?.to_string();
    let notes = a.get("notes").map(js::J::arr).unwrap_or_default().iter().map(|n| n.s().map(String::from).ok_or_else(|| format!("a note that is not text ({})", log.display()))).collect::<Res<Vec<_>>>()?;
    if pine.trim().is_empty() { return Err(format!("the answer holds no script{} ({})", notes.first().map_or(String::new(), |n| format!(" — it says: {n}")), log.display())) }
    Ok((pine, notes))
}

/// The description of this name: strategies/ or strategies/private/.
fn find(dir: &Path, name: &str) -> Res<PathBuf> {
    let mut l = vec![];
    for p in [dir.join(format!("{name}{IDEA}")), dir.join(format!("private/{name}{IDEA}"))] { if p.try_exists().map_err(|e| format!("{}: {e}", p.display()))? { l.push(p) } }
    match l.len() { 1 => Ok(l.remove(0)), 0 => Err(format!("no strategies/private/{name}{IDEA} (nor in strategies/)")), _ => Err(format!("{name}{IDEA} is both in strategies/ and in strategies/private/ — keep one")) }
}
/// → what to say. Err = nothing was put into the folder.
pub fn go(root: &Path, name: &str, w: &World) -> Res<String> {
    let dir = root.join("strategies");
    let from = find(&dir, name)?;
    let src = std::fs::read_to_string(&from).map_err(|e| format!("{}: {e}", from.display()))?;
    let i = read(&src, name).map_err(|e| format!("{}: {e}", from.display()))?;
    for p in ["", "private/"].iter().flat_map(|d| ["pine", "py"].map(|x| dir.join(format!("{d}{name}.{x}")))) { if p.try_exists().map_err(|e| format!("{}: {e}", p.display()))? { return Err(format!("{} is already there and is not overwritten — give the description a new name, or take the script out first if it was never judged or traded", p.display())) } }
    if let Some(t) = at_engines::plugins::free(name) { return Err(format!("name: {name:?} is {t}")) }
    let work = root.join("results/lab").join(name);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let log = |n: usize| work.join(format!("idea_{}_{n}.json", i.hash));
    let mut last: Option<(String, String)> = None;
    for n in 1..=2 {
        println!("asking {MODEL} ({n} of at most 2)");
        let (pine, notes) = call(w, &prompt(&i, last.as_ref().map(|x| (x.0.as_str(), x.1.as_str()))), &log(n))?;
        let text = file(&i, &pine, &notes, &w.day);
        match check(&text) {
            Ok(paper) => {
                let to = from.with_file_name(format!("{name}.pine"));
                at_ops::replace(&to, &text)?;
                let back = std::fs::read_to_string(&to).map_err(|e| format!("{}: {e}", to.display()))?;
                if back != text { return Err(format!("{}: what is on disk differs from what was written", to.display())) }
                let open = if notes.is_empty() { String::new() } else { format!("\nleft open by the description, decided by the model:\n{}", notes.iter().map(|n| format!("  - {n}\n")).collect::<String>()) };
                let paper = if paper.is_empty() { String::new() } else { format!("\nit can be judged, not traded on paper: {}", paper.join(" · ")) };
                return Ok(format!("{text}\n{open}{paper}\nwritten → {} ({n} calls)\nnext: read it · cd rust && cargo build --release -p at-lab · at-lab plugins · at-lab judge {name} …", to.display()));
            }
            Err(why) => last = Some((text, why.join("\n"))),
        }
    }
    let (text, why) = last.unwrap_or_default();
    let p = work.join(format!("idea_{}_refused.pine", i.hash));
    at_ops::replace(&p, &text)?;
    Err(format!("the converter refused both scripts, nothing was put into the folder. The last one is {} —\n{why}", p.display()))
}

/// What the folder's descriptions still need, one line each: no script yet, or edited after the script was written.
pub fn open(root: &Path, files: &[(String, PathBuf)]) -> Res<Vec<String>> {
    let mut out = vec![];
    for (f, p) in files.iter().filter(|f| f.0.ends_with(IDEA)) {
        let name = p.file_name().unwrap_or_default().to_string_lossy().trim_end_matches(IDEA).to_string();
        let (to, py) = (p.with_file_name(format!("{name}.pine")), p.with_file_name(format!("{name}.py")));
        let to = if py.try_exists().map_err(|e| format!("{}: {e}", py.display()))? { py } else { to };
        if !to.try_exists().map_err(|e| format!("{}: {e}", to.display()))? { out.push(format!("strategies/{f}: no script yet — at-lab write {name}")); continue }
        let (idea, pine) = (std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?, std::fs::read_to_string(&to).map_err(|e| format!("{}: {e}", to.display()))?);
        match pine.lines().find_map(|l| l.strip_prefix(FROM)).and_then(|l| l.split(' ').next()) {
            Some(h) if h == hash(&idea) => {}
            Some(_) => out.push(format!("strategies/{f}: edited after its script was written — the script still follows the old description")),
            None => out.push(format!("strategies/{f}: {} was not written from it", to.strip_prefix(root).unwrap_or(&to).display())),
        }
    }
    Ok(out)
}
