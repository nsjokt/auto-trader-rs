//! at-lab — measures strategy candidates in many cells at once: exchange, market, symbols, interval. It only measures (trading and config stay as they are; only `data --fetch` changes data/).
//!   at-lab list
//!   at-lab plugins [--root repository]
//!     One line per strategy file in strategies/: refused (reason and line number) · ready · judged (verdict and day) · changed since the judgement · unknown. Exit code 1 when a file is refused or the folder changed after the build.
//!     Put a file in and build, and it is a candidate (name = file name). Verdicts are read from results/lab/<name>/ — one made with judge --out does not show here.
//!   at-lab write <name> [--root repository]
//!     strategies/private/<name>.idea.md (a strategy in words) → <name>.pine next to it, written by the subscription's model: one call, a second one when the converter refuses the first script. Never overwrites a script.
//!   at-lab <candidate|operating strategy> --venues binance --markets spot --targets BTC+ETH,SOL --tfs 2h,1d
//!          [--sets name,…] [--start date] [--end date] [--no-common] [--min-trades 20] [--workers N] [--data folder] [--out folder] [--trades file] [--root repository]
//!   at-lab judge <candidate> --venues binance,okx,bybit --markets perp --targets BTC+ETH --tfs 1d [--sets name] [--checks set] [--settle settlement folder] [--workers N] [--data folder] [--out folder] [--root repository]
//!     Promotion verdict (one cell, first exchange = where it would run). The period is always all of the data — it cannot be chosen. Exit code 0 pass · 2 fail, unknown or caution · 1 the run failed. Writes neither config nor waiting list.
//!     --targets: a comma = another cell, + = the symbols of one cell · --no-common = each cell uses all its own data instead of the common period · --trades = one line per trade
//!   at-lab checks [--root repository]
//!     Every check of the verdict and the sets of them in config/judge.yaml: which decide, with which limit, and which are for reading.
//!   at-lab calibrate [--venue binance] [--market spot] [--targets BTC+ETH] [--tf 1d] [--rules channel,…] [--runs 400] [--first 0] [--workers N] [--data folder] [--out file] [--root repository]
//!     How often the judge is wrong: judges rules that enter by dice and rules on prices whose direction was tossed anew (every pass is a mistake), then the same with a trend of known size put in (every miss is one). Keeps no count of tries.
//!   at-lab wide <bundle> [--rules name,…] [--data folder] [--workers N] [--out file] [--root repository]
//!     Rules that look at thirty coins side by side (ranks, distance to BTC, several exchanges), moved from the archive branch: returns per rule and exchange over the period they were registered for. No verdict: what became of them stands in their files.
//!   at-lab data [--fetch] [--venues …] [--markets …] [--targets BTC+ETH,SOL] [--tfs …] [--data folder] [--workers N] [--root repository]
//!     Before measuring, looks at the bar and funding files the cells will read: end time · missing bars · bad values. Exit code 1 when one is stale, missing or faulty.
//!     --fetch = gets the files that are missing for the symbols named in --targets, continues stale files from the exchange, asks it for the bars missing in between (what it does not have either is written to data/holes.json) and looks again. A cell stops at a hole nobody asked about. When an overlapping bar differs from the exchange's value it says so and replaces it
//!     Without chosen symbols, faults count in every file, but stale and missing only for BTC, ETH and SOL (files that stopped with a delisting are among them). The inputs for replaying operating strategies (copy of the quote store, 1m bars) are checked by at-ops settle
//!   at-lab pine-survey <source folder> --bars bar folder --out table.csv [--gt TV results.json] [--only text] [--workers N] [--root repository]
//!     A table of Pine files converted, built and run one by one. With TV results the net profit is compared (within 2 % or 1.0).
//!   at-lab import <file.pine | https://www.tradingview.com/script/…> [--name name] [--long condition] [--short condition] [--exit condition] [--hold bars] [--venues … --markets … --targets … --tfs … other arguments of the matrix] [--settle settlement folder]
//!     For an address, the source on that public page is saved in results/pine/ and used. A page without its source, such as a protected script, is 'not received'.
//!     Turns one Pine file into a candidate, builds it and runs the matrix, and with one market, one symbol cell and one interval goes on to judge. strategy() uses its own entries and exits, indicator() the conditions ('RSI<30' · 'Buy' · 'Fast>Slow').
//!   at-lab ledger <coin|us|pos|sns> [--stop] [--rule-a] [--data folder] [--root repository]
//!     Verdict of an LLM judgement ledger (exactly the registered documents of M61, M62, M65 and M66; the clock starts at the first Opus cycle). Before its time it only says how many days and trades there are. When the time has come it fetches quotes, judges once and leaves results/m61, m62, m65 or m66/verdict.json.
//!     --stop = the operation check after 30 days (one-sided, resting, failing) · --rule-a = proposal A (coin only, and only after M61 has its verdict) → results/m61/rule_a.json. Exit code 0 pass or go on · 2 fail, stop or not yet · 1 the run failed
//!   at-lab llm data [--data folder] [--root repository]
//!   at-lab llm check [--bundle name] [--data folder] [--root repository]
//!     Looks at the registration of new indicator bundles (config/llm_trials.yaml): refuses repeated cells and explanations that do not fit, and shows the values the model would see and how the simple rule did over the last 2 years (for reference). Does not call the model.
//!   at-lab llm ask --variant <name|all> --cycle 2026-11-20T08:02:00+00:00 [--dry] · at-lab llm guess --n 2 [--dry]
//!   at-lab words <name> --from 2024-01-01 --to 2025-12-31 --every 1d|4h [--window 30] [--per 25] [--calls N] [--tag x] · at-lab words <name> --agree <run> <run>
//!     Backtest of strategies/<name>.llm.md, many past moments in one call (M107.4c-2). Without --calls it only tells how many calls that takes. Results = results/lab/words/<name>/ of the main folder
//!   at-lab llm score [--confirm]
//!     LLM trading research (M105, docs/2026-12-28-m105-llm-rnd-design.md). data = fetches past raw data into results/lab/llm/raw/ and builds every registered prompt. ask = asks one cycle once per variant, guess = lets the model guess symbol and month from the masked data.
//!     Calls go up to calls_total of config/llm_variants.yaml (all so far together, failed ones too, counted from any working folder in results/lab/llm/ask/calls.jsonl of the main folder). Skips what has an answer, rests around the ledgers' cycles, and stops when another model answers or a call fails. --dry = only how many calls and characters, without calling.
//!     score = the registered verdict. Until all answers are there it only says 'not yet'. --confirm = the confirmation span (only once, when a variant passed the selection span).
//! Result = results/lab/<name>/<date>/{cells.csv,summary.md}. Last line = verdict; exit code 1 when a cell failed or none was run.
use at_engines::spec::days;
use at_lab::fetch;
use at_lab::{candidates, matrix, Res};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

fn go() -> Res<(String, i32)> {
    let usage = "usage: at-lab list | at-lab plugins | at-lab [judge] <name> --venues … --markets … --targets … --tfs …";
    let mut it = std::env::args().skip(1);
    let mut name = it.next().ok_or(usage)?;
    let judge = name == "judge";
    if judge { name = it.next().ok_or(usage)? }
    if name == "pine-survey" {
        let (from, mut f) = (PathBuf::from(it.next().ok_or(usage)?), HashMap::new());
        while let Some(x) = it.next() { if !["--bars", "--out", "--gt", "--only", "--workers", "--root"].contains(&x.as_str()) { return Err(format!("unknown argument {x}")) } let v = it.next().ok_or_else(|| format!("{x} has no value"))?; f.insert(x, v); }
        let need = |k: &str| f.get(k).map(PathBuf::from).ok_or_else(|| format!("{k} is needed"));
        let out = need("--out")?;
        let a = at_lab::survey::Ask { from, bars: need("--bars")?, gt: f.get("--gt").map(PathBuf::from), work: std::env::temp_dir().join(format!("pine-survey-{}", std::process::id())), root: at_ops::root(f.get("--root"))?, workers: f.get("--workers").map_or(Ok(4), |v| v.parse().map_err(|_| format!("--workers: not a number ({v})")))?, only: f.get("--only").cloned().unwrap_or_default(), out };
        return Ok((at_lab::survey::go(&a)?, 0));
    }
    if name == "ledger" {
        let (mut a, mut data) = (at_lab::ledger::Ask { which: it.next().ok_or("usage: at-lab ledger coin|us|pos|sns [--stop] [--rule-a]")?, stop: false, rule_a: false, data: PathBuf::new(), root: PathBuf::new(), now: (at_ops::now_s() * 1000.0) as i64,
            get: &|u| { std::thread::sleep(std::time::Duration::from_millis(300)); at_jobs::ledger::collect::http_get(u) } }, None);      // 90 days of 1m bars = hundreds of requests — the call limit is shared with the operating bot, which has the same address
        let mut root = None;
        while let Some(x) = it.next() {
            match x.as_str() { "--stop" => a.stop = true, "--rule-a" => a.rule_a = true, "--data" => data = Some(it.next().ok_or("--data has no value")?), "--root" => root = Some(it.next().ok_or("--root has no value")?), _ => return Err(format!("ledger does not take {x}")) }
        }
        a.root = at_ops::root(root.as_ref())?;
        if root.is_none() { a.root = at_lab::llm::main_tree(&a.root)? }      // judged only once — looks at the results of the main folder, so that another working folder cannot measure it again
        a.data = data.map_or(a.root.join("data"), PathBuf::from);
        return at_lab::ledger::run(&a);
    }
    if name == "calibrate" {
        let mut f: HashMap<String, String> = HashMap::new();
        while let Some(x) = it.next() { if !["--venue", "--market", "--targets", "--tf", "--rules", "--runs", "--first", "--workers", "--data", "--out", "--root"].contains(&x.as_str()) { return Err(format!("unknown argument {x}")) } let v = it.next().ok_or_else(|| format!("{x} has no value"))?; f.insert(x, v); }
        let (root, now) = (at_ops::root(f.get("--root"))?, at_ops::now_s());
        let text = |k: &str, d: &str| f.get(k).map_or(d.to_string(), |s| s.clone());
        let num = |k: &str, d: usize| f.get(k).map_or(Ok(d), |v| v.parse::<usize>().map_err(|_| format!("{k}: not a number ({v})")));
        let a = at_lab::calibrate::Ask { data: f.get("--data").map_or(root.join("data"), PathBuf::from), venue: text("--venue", "binance"), market: text("--market", "spot"), target: text("--targets", "BTC+ETH").to_uppercase(), tf: text("--tf", "1d"), rules: text("--rules", "channel").split(',').map(String::from).collect(), runs: num("--runs", 400)?, first: num("--first", 0)? as u64, workers: num("--workers", std::thread::available_parallelism().map_err(|e| e.to_string())?.get())?, now, plans: at_lab::checks::plans(&root)? };
        let md = at_lab::calibrate::run(&a)?;
        let out = f.get("--out").map_or(root.join("results/lab/calibrate").join(format!("{}.md", at_ops::settle::today(now))), PathBuf::from);
        if let Some(d) = out.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))? }
        at_ops::replace(&out, &md)?;
        print!("{md}");
        return Ok((format!("→ {}", out.display()), 0));
    }
    if name == "llm" { return at_lab::llm::run(it) }
    if name == "words" { return at_lab::llm::words::run(it) }
    if name == "import" {
        let from = it.next().ok_or(usage)?;
        let page = from.starts_with("http").then(|| fetch::slug(&from)).transpose()?;
        let (mut a, mut rest) = (at_lab::pine::import::Ask { from: PathBuf::from(page.as_ref().map_or(from.as_str(), |s| s.split_once('-').map_or(s, |x| x.1))), root: at_ops::root(None)?, ..Default::default() }, vec![]);
        a.name = at_lab::pine::import::name(&a.from);
        while let Some(x) = it.next() {
            if x == "--no-common" { rest.push((x, String::new())); continue }
            let v = it.next().ok_or_else(|| format!("{x} has no value"))?;
            match x.as_str() { "--name" => a.name = at_lab::pine::import::name(&PathBuf::from(v)), "--long" => a.long = v, "--short" => a.short = v, "--exit" => a.exit = v, "--hold" => a.hold = v.parse().map_err(|_| format!("--hold {v}"))?, "--root" => a.root = at_ops::root(Some(&v))?, _ => rest.push((x, v)) }
        }
        if let Some(s) = &page { a.from = fetch::save(&a.root, s, &at_jobs::web::get)?; println!("fetched → {}", a.from.display()) }
        at_lab::pine::import::go(&a)?;
        println!("candidate {} registered and built → rust/at-lab/src/{{candidates,pine}}/{}.rs", a.name, a.name);
        if rest.is_empty() { return Ok((format!("next: at-lab {} --venues … --markets … --targets … --tfs …", a.name), 0)) }
        // With the executable just built — the running one does not have this candidate
        let run = |judge: bool| -> Res<i32> {
            let mut c = std::process::Command::new(a.root.join("rust/target/release/at-lab"));
            if judge { c.arg("judge"); }
            c.arg(&a.name).args(["--root"]).arg(&a.root);
            for (k, v) in rest.iter().filter(|r| if judge { ["--venues", "--markets", "--targets", "--tfs", "--workers", "--data", "--settle"].contains(&r.0.as_str()) } else { r.0 != "--settle" }) { c.arg(k); if !v.is_empty() { c.arg(v); } }
            c.status().map_err(|e| format!("at-lab: {e}"))?.code().ok_or_else(|| "at-lab was ended by a signal".into())
        };
        let code = run(false)?;
        if code != 0 { return Err(format!("the matrix ended with {code}")) }
        let one = ["--markets", "--targets", "--tfs"].iter().all(|k| rest.iter().any(|r| r.0 == *k && !r.1.contains(',')));
        return if one { Ok((String::new(), run(true)?)) } else { Ok(("no verdict for more than one cell — one at a time with at-lab judge".into(), 0)) };
    }
    if name == "wide" {
        let u = "usage: at-lab wide <bundle> [--rules name,…] [--data folder] [--workers N] [--out file] [--root repository]";
        let id = it.next().ok_or(u)?;
        let mut f: HashMap<String, String> = HashMap::new();
        while let Some(x) = it.next() { if !["--rules", "--data", "--workers", "--out", "--root"].contains(&x.as_str()) { return Err(format!("unknown argument {x}")) } let v = it.next().ok_or_else(|| format!("{x} needs a value"))?; f.insert(x, v); }
        let b = at_lab::wide::all().iter().find(|b| b.id == id).ok_or_else(|| format!("no bundle {id} — {}", at_lab::wide::all().iter().map(|b| b.id).collect::<Vec<_>>().join(", ")))?;
        let root = at_ops::root(f.get("--root"))?;
        let only: Vec<String> = f.get("--rules").map_or(vec![], |r| r.split(',').map(str::to_string).collect());
        let workers = f.get("--workers").map_or(Ok(8), |w| w.parse().map_err(|_| format!("--workers {w}")))?;
        let (rows, md) = at_lab::wide::run(&f.get("--data").map_or(root.join("data"), PathBuf::from), b, &only, workers)?;
        let out = f.get("--out").map_or(root.join("results/lab/wide").join(format!("{id}-{}.md", at_ops::settle::today(at_ops::now_s()))), PathBuf::from);
        if let Some(d) = out.parent() { std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))? }
        at_ops::replace(&out, &md)?;
        if rows.is_empty() { return Err(format!("{}: not one rule ran", out.display())) }
        return Ok((format!("{} rows → {}", rows.len(), out.display()), 0));
    }
    if name == "list" {
        for c in candidates::all() { println!("{:<22} {} · parameter sets {}", c.id, c.what, c.sets.len()) }
        for b in at_lab::wide::all() { println!("{:<22} {} · rules {} (at-lab wide)", b.id, b.what, b.rules.len()) }
        println!("operating strategies: {}", at_engines::registry::strategies().iter().map(|s| s.decl.id).collect::<Vec<_>>().join(" "));
        return Ok((String::new(), 0));
    }
    if name == "write" {
        let u = "usage: at-lab write <name> [--root repository]";
        let (what, root) = match (it.next(), it.next().as_deref(), it.next(), it.next()) { (Some(n), None, ..) => (n, None), (Some(n), Some("--root"), Some(r), None) => (n, Some(r)), _ => return Err(u.into()) };
        let w = at_lab::idea::World { bin: "claude", day: at_ops::settle::today(at_ops::now_s()), clock: &|| (at_ops::now_s() * 1000.0) as i64, nap: &|s| std::thread::sleep(std::time::Duration::from_secs_f64(s)) };
        return at_lab::idea::go(&at_ops::root(root.as_ref())?, &what, &w).map(|s| (s, 0));
    }
    if name == "checks" {
        let root = match (it.next().as_deref(), it.next(), it.next()) { (None, ..) => None, (Some("--root"), Some(r), None) => Some(r), _ => return Err("usage: at-lab checks [--root repository]".into()) };
        return Ok((at_lab::checks::table(&at_lab::checks::plans(&at_ops::root(root.as_ref())?)?).trim_end().into(), 0));
    }
    if name == "plugins" {
        let root = match (it.next().as_deref(), it.next(), it.next()) { (None, ..) => None, (Some("--root"), Some(r), None) => Some(r), _ => return Err("usage: at-lab plugins [--root repository]".into()) };
        let (t, ok) = at_lab::plugins::table(at_engines::plugins::BUILT, at_engines::plugins::WORDS, &at_ops::root(root.as_ref())?)?;
        return Ok((t, i32::from(!ok)));
    }
    let (mut f, mut common, mut fetch_data) = (HashMap::new(), true, false);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--no-common" | "--start" | "--end" | "--min-trades" | "--trades" if judge => return Err(format!("a verdict does not take {x} — with a chosen span or bar it would be no verdict")),
            "--settle" | "--checks" if !judge => return Err(format!("{x} only goes with judge")),
            "--no-common" => common = false,
            "--fetch" => fetch_data = true,
            "--venues" | "--markets" | "--targets" | "--tfs" | "--sets" | "--start" | "--end" | "--min-trades" | "--workers" | "--data" | "--out" | "--settle" | "--checks" | "--trades" | "--root" => { let v = it.next().ok_or_else(|| format!("{x} has no value"))?; f.insert(x, v); }
            _ => return Err(format!("unknown argument {x}\n{usage}")),
        }
    }
    let list = |k: &str| -> Vec<String> { f.get(k).map_or(vec![], |v: &String| v.split(',').map(|x| x.trim().to_string()).collect()) };
    let need = |k: &str| Some(list(k)).filter(|l| !l.is_empty() && l.iter().all(|x| !x.is_empty())).ok_or_else(|| format!("{k} is needed\n{usage}"));
    let num = |k: &str, d: usize| f.get(k).map_or(Ok(d), |v| v.parse::<usize>().map_err(|_| format!("{k}: not a number ({v})")));
    let date = |k: &str| f.get(k).map(|v| days(v).map(|d| d as f64 * 86400.0)).transpose();
    let (root, now, t0) = (at_ops::root(f.get("--root"))?, at_ops::now_s(), Instant::now());
    let cores = std::thread::available_parallelism().map_err(|e| e.to_string())?.get();
    if fetch_data && name != "data" { return Err("--fetch only goes with data".into()) }
    if name == "data" {
        if let Some(k) = f.keys().map(String::as_str).chain((!common).then_some("--no-common")).find(|k| !["--venues", "--markets", "--targets", "--tfs", "--data", "--workers", "--root"].contains(k)) { return Err(format!("data does not take {k}")) }
        let coins: Vec<String> = list("--targets").iter().flat_map(|t| t.split('+')).map(|x| x.trim().to_uppercase()).collect();
        let (data, bases) = (f.get("--data").map_or(root.join("data"), PathBuf::from), [&list("--venues")[..], &list("--markets"), &coins, &list("--tfs")]);
        let look = || at_lab::data::check(&data, bases, num("--workers", cores)?, now);
        if fetch_data { for d in ["ohlcv", "futures"] { std::fs::create_dir_all(data.join(d)).map_err(|e| format!("{}: {e}", data.display()))? } }
        let mut l = look()?;
        if fetch_data {
            let bad = at_lab::data::fetch(&data, &l, &at_jobs::web::get, std::time::Duration::from_millis(250), now);
            if !bad.is_empty() { return Err(format!("files missing {} — {}", bad.len(), bad.join(" · "))) }
            l = look()?;
        }
        let bad = l.iter().filter(|i| i.fails()).count();
        let line = format!("of {} data files, stale, none, holes or defect: {bad}", l.len());
        println!("{}", at_lab::data::table(&l));
        return if bad > 0 { Err(line) } else { Ok((line, 0)) };
    }
    let main = if root.join(".git").exists() { at_lab::llm::main_tree(&root)? } else { root.clone() };
    let book = at_lab::trials::Book { file: main.join("results/lab/trials.jsonl"), web: main.join("reports/judge") };
    let mut a = matrix::Ask { data: f.get("--data").map_or(root.join("data"), PathBuf::from), venues: need("--venues")?, markets: need("--markets")?, targets: need("--targets")?.iter().map(|x| x.to_uppercase()).collect(), tfs: need("--tfs")?, sets: list("--sets"),
        start: date("--start")?, end: date("--end")?, common, min_trades: num("--min-trades", 20)?, workers: num("--workers", cores)?, now, root, name };
    let out = f.get("--out").map_or(a.root.join("results/lab").join(&a.name).join(at_ops::settle::today(now)), PathBuf::from);
    if judge {
        let (v, line) = at_lab::judge::run(&a, f.get("--checks").map(String::as_str), &f.get("--settle").map_or(a.root.join("results/settlement"), PathBuf::from), &out, &book)?;
        return Ok((line.clone(), if v == "pass" && line.starts_with("verdict: ") { 0 } else { 2 }));      // "verdict by <set>: pass" = another set than the one in use, no pass
    }
    let lab = candidates::find(&a.name);
    if lab.is_some() {
        let cut = at_lab::trials::cut(now);
        if a.end.is_some_and(|e| e > cut) { return Err(format!("--end: a candidate is measured up to {} at most — the year after it is opened once, by at-lab judge", at_engines::spec::iso_day((cut / 86400.0) as i64))) }
        a.end = a.end.or(Some(cut));
        println!("measured up to {}. The year after it stays closed until at-lab judge opens it, once", at_engines::spec::iso_day((cut / 86400.0) as i64));
    }
    let rows = matrix::run(&a)?;
    if let Some(c) = lab {
        let l = rows.iter().filter(|r| r.state == matrix::State::Ran).map(|r| { let set = c.sets.iter().find(|s| s.name == r.set).ok_or_else(|| format!("no parameter set {}", r.set))?; Ok((at_lab::trials::key(c, set, &r.at[1], &r.at[2], &r.at[3])?, format!("{} {}", r.set, r.at[1..].join(" ")))) }).collect::<at_lab::Res<Vec<_>>>()?;
        println!("tried for this idea so far: {}", book.tried(&a.name, &l, now)?);
    }
    matrix::save(&out, &a, &rows)?;
    if let Some(p) = f.get("--trades") { at_ops::replace(&PathBuf::from(p), &matrix::trades_csv(&rows))? }
    for l in rows.iter().filter_map(matrix::told).take(10) { println!("{l}") }
    for r in rows.iter().filter(|r| r.state == matrix::State::Missing).take(10) { println!("no data {} {}: {}", r.at.join("/"), r.set, r.why) }
    for r in rows.iter().filter(|r| r.state == matrix::State::Failed).take(10) { println!("failed {} {}: {}", r.at.join("/"), r.set, r.why) }
    let line = format!("{} · {:.1} s → {}", matrix::counts(&rows), t0.elapsed().as_secs_f64(), out.display());
    if rows.iter().any(|r| r.state == matrix::State::Failed) || !rows.iter().any(|r| r.state == matrix::State::Ran) { return Err(line) }
    Ok((line, 0))
}

fn main() {
    match go() { Ok((l, code)) => { if !l.is_empty() { println!("{l}") } std::process::exit(code) }, Err(e) => { println!("failed: {e}"); std::process::exit(1) } }
}
