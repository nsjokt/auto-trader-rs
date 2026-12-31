//! Two Claude Code hooks. guard = asks the user before live switches or sizing values change (CLAUDE.md §0), checkpoint = keeps the facts of disk, git and containers before a summary (compact) and puts them into a new session.
//! Wiring = .claude/settings.json → .claude/hooks/run.sh (which handles the case without an executable).
use crate::Res;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

// ── watch over live switches ──
/// Names that are risky anywhere in a line, and names looked at only at the start of a line (so that a word in a description does not make it ask).
const ANY: [&str; 6] = ["CONFIRM_PRODUCTION", "initial_capital_usd", "capital_weight", "HEDGE_SHORT_MAX_LEVERAGE", "max_capital_usd", "base_capital_usd"];
/// Names also written inside a group ({…}). Only with a number as value — `seed: u64` of a Rust struct is no setting.
const NUMBER: [&str; 2] = ["deploy_frac", "seed"];
const HEAD: [&str; 9] = ["leverage", "position_pct", "max_position_pct", "max_position_frac", "risk_pct", "deploy_frac", "max_notional_per_coin_usd", "max_concurrent", "fraction"];
/// A description after the value is not the value.
fn value(l: &str) -> &str { l.char_indices().find(|(i, c)| *c == '#' && l[..*i].ends_with([' ', '\t'])).map_or(l, |(i, _)| &l[..i]).trim() }
/// Every place that gives that name a value — so that one where only the name appears (grep name …) does not hide a later one.
fn sets<'a>(l: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> { l.match_indices(name).filter_map(|(i, k)| l[i + k.len()..].trim_start().strip_prefix(['=', ':']).map(str::trim_start)) }
fn risky(section: &str, l: &str) -> bool {
    let v = value(l);
    let head = v.trim_start_matches("- ").split_once(':').map_or("", |(k, _)| k.trim());
    !v.is_empty() && !v.starts_with('#') && (ANY.iter().any(|k| v.contains(k)) || HEAD.contains(&head) || sets(v, "TRADING_MODE").next().is_some()
        || NUMBER.iter().any(|k| v.split(&format!("{k}:")).skip(1).any(|x| x.trim_start().trim_start_matches(['"', '\'']).starts_with(|c: char| c.is_ascii_digit() || c == '.')))
        || head == "mode" && ["canary", "production", "live"].iter().any(|m| v.contains(m))
        || ["strategy_weights", "isolation"].contains(&section) && l.starts_with([' ', '\t'])
        || at_engines::registry::find(section).is_some_and(|s| s.sizes.iter().any(|k| v.contains(&format!("{k}:")))))      // keys that set a strategy's order size (registration `sizes`)
}
/// The risky lines in the order written. Collected as a set, two equal lines (two wallets of 5000) would look unchanged when one of them is changed.
fn lines(t: &str) -> Vec<String> {
    let (mut out, mut section) = (vec![], "");
    for l in t.lines() {
        if let Some((k, _)) = l.split_once(':').filter(|(k, _)| !k.is_empty() && !l.starts_with('#') && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) { section = k }
        if risky(section, l) { out.push(format!("{section}: {}", value(l))); }
    }
    out
}
/// Does it change the config through the shell — the text afterwards cannot be known beforehand, so every known way of writing config.yaml or .env (the trading mode is there) makes it ask: in-place edits of sed and perl, redirects, tee, cp, mv, git restore, writes from scripts.
fn shell(c: &str) -> Option<String> {
    let c = &c.replace("\\\n", " ").replace(">|", ">");
    if let Some(v) = sets(c, "CONFIRM_PRODUCTION").find(|v| !v.is_empty()) { return Some(format!("CONFIRM_PRODUCTION={}", v.chars().take(12).collect::<String>())) }
    if c.match_indices("TRADING_MODE=").map(|(i, k)| &c[i + k.len()..]).any(|v| !v.is_empty() && !v.starts_with(char::is_whitespace) && !v.trim_start_matches(['"', '\'']).starts_with("paper")) { return Some("TRADING_MODE".into()) }
    if c.match_indices("mode:").any(|(i, _)| ["canary", "production"].iter().any(|m| c[i + 5..].trim_start().starts_with(m))) { return Some("mode: canary·production".into()) }
    let bare = |w: &str| w.trim_matches(['"', '\'', '`', '$', '(', ')', ',', '{', '}']).to_string();
    let base = |w: &str| bare(w).rsplit(['/', '=']).next().unwrap_or("").to_string();
    let cfg = |w: &str| { let b = base(w); b.ends_with("config.yaml") || b == "private.yaml" || b == ".env" || b.starts_with(".env.") && b != ".env.example" };
    let written = c.split(['\n', ';', '|', '&']).any(|s| {
        let w: Vec<&str> = s.split_whitespace().collect();
        let cmd = |l: &[&str]| w.iter().position(|x| l.contains(&base(x).as_str()));
        let inplace = w.iter().any(|x| x.starts_with('-') && !x.starts_with("--") && x.contains('i') || x.starts_with("--in-place"));
        let over = s.match_indices('>').any(|(i, _)| s[i + 1..].trim_start_matches('>').split_whitespace().next().is_some_and(&cfg));
        // For commands that move things only the first place (the source) is read. Whatever follows (2>/dev/null, a comment), from the second on they count as written to. mv removes the first place too
        let copied = |l: &[&str], from: usize| cmd(l).is_some_and(|i| w[i + 1..].iter().filter(|x| !x.starts_with('-')).skip(from).any(|x| cfg(x)));
        let here = cmd(&["cp", "mv", "install", "ln", "rsync"]).is_some_and(|i| w[i + 1..].iter().any(|x| cfg(x)) && w[i + 1..].iter().any(|x| ["." , "./"].contains(x)));
        over || here || copied(&["cp", "install", "ln", "rsync"], 1) || copied(&["mv", "tee", "truncate", "dd"], 0)
            || w.iter().any(|x| cfg(x)) && (cmd(&["sed", "gsed", "perl", "ruby", "awk", "gawk"]).is_some() && inplace || cmd(&["git"]).is_some() && cmd(&["checkout", "restore", "apply"]).is_some())
    });
    let python = |b: &str| b.strip_prefix("python").is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'));
    let script = c.split(|x: char| x.is_whitespace() || ";|&".contains(x)).any(|w| { let b = base(w); python(&b) || ["node", "nodejs", "ts-node", "tsx", "bun", "deno", "ruby", "perl"].contains(&b.as_str()) })
        && c.split(|x: char| x.is_whitespace() || "'\"(),;`".contains(x)).any(&cfg)
        && (c.match_indices("write").any(|(i, _)| !c[..i].ends_with(|x: char| x.is_alphanumeric())) || ["'w'", "\"w\"", "'a'", "\"a\"", "'r+'", "\"r+\"", "dump("].iter().any(|w| c.contains(w)));
    (written || script).then(|| "config.yaml or .env changed from the shell (what changes cannot be known beforehand)".into())
}
/// The reason to ask. None when there is none. For an edit the whole file before and after is compared, and only a change in the risky lines asks (equal lines that came along as context pass).
pub fn guard(d: &Value) -> Res<Option<String>> {
    let (tool, i) = (d["tool_name"].as_str().ok_or("no tool_name")?, d["tool_input"].as_object().ok_or("tool_input is not an object")?);
    let s = |v: &Value, k: &str| v[k].as_str().map(String::from).ok_or_else(|| format!("{tool}: no {k}"));
    let input = &d["tool_input"];
    if tool == "Bash" { return Ok(shell(&s(input, "command")?)) }
    if !["Edit", "MultiEdit", "Write"].contains(&tool) { return Ok(None) }
    let mut old = match i.get("file_path").and_then(Value::as_str).map(std::fs::read) {
        Some(Ok(b)) => String::from_utf8_lossy(&b).into_owned(),
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("could not read the file to edit: {e}")),
        _ => String::new(),      // a new file
    };
    let mut new = old.clone();
    if tool == "Write" { new = s(input, "content")? } else {
        let l = if tool == "MultiEdit" { input["edits"].as_array().cloned().ok_or("no edits")? } else { vec![input.clone()] };
        for e in &l {
            let (a, b) = (s(e, "old_string")?, s(e, "new_string")?);
            if !a.is_empty() && new.contains(&a) { new = if e["replace_all"] == true { new.replace(&a, &b) } else { new.replacen(&a, &b, 1) } }
            else { old += &format!("\n{a}"); new += &format!("\n{b}") }      // pieces not found in the file are compared with each other
        }
    }
    let (a, b) = (lines(&old), lines(&new));
    if a == b { return Ok(None) }
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();      // shows the first line that differs
    let at = |l: &[String]| l.get(same).cloned().unwrap_or("(nothing)".into());
    Ok(Some(format!("{} → {}", at(&a), at(&b)).chars().take(200).collect()))
}

// ── session record ──
/// One outside command. Cut off when it hangs — so that the hook does not hold the session (the day docker stopped).
fn ask(root: &Path, c: &[&str], s: u64) -> Res<String> {
    let mut p = Command::new(c[0]).args(&c[1..]).current_dir(root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{}: {e}", c[0]))?;
    let (mut o, mut e) = (p.stdout.take().ok_or("no output")?, p.stderr.take().ok_or("no output")?);
    let err = std::thread::spawn(move || { let mut b = vec![]; e.read_to_end(&mut b).map(|_| b) });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let mut b = vec![]; let r = o.read_to_end(&mut b).map(|_| b); tx.send(r).ok(); });      // thrown away if the receiver has already left
    let Ok(out) = rx.recv_timeout(Duration::from_secs(s)) else {
        p.kill().and_then(|_| p.wait()).map_err(|x| format!("{}: no answer for {s} s and could not be cut off either: {x}", c[0]))?;
        return Err(format!("{}: no answer for {s} s", c[0]))
    };
    let (st, out) = (p.wait().map_err(|x| x.to_string())?, out.map_err(|x| x.to_string())?);
    if st.success() { return Ok(String::from_utf8_lossy(&out).trim_end().to_string()) }
    let b = err.join().map_err(|_| "could not read the error output")?.map_err(|x| x.to_string())?;
    Err(format!("{} {st}: {}", c[0], String::from_utf8_lossy(&b).trim().chars().take(200).collect::<String>()))
}
fn containers(root: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let exe = ["/usr/local/bin/docker".to_string(), "/opt/homebrew/bin/docker".into(), format!("{home}/.orbstack/bin/docker"), "/usr/bin/docker".into()].into_iter().find(|p| Path::new(p).exists()).unwrap_or("docker".into());      // the hook's PATH is short
    match ask(root, &[&exe, "ps", "-a", "--filter", "label=com.docker.compose.project=autotrader-prod", "--format", "{{.Label \"com.docker.compose.service\"}}: {{.Status}}"], 5) {
        Err(e) => format!("❔ could not read the state of the containers — {e}"),
        Ok(o) if o.is_empty() => "⚠️ not one autotrader-prod container".into(),
        Ok(o) => { let mut l: Vec<&str> = o.lines().collect(); l.sort_unstable(); format!("🐳 {}", l.join(" | ")) }
    }
}
fn pending(root: &Path) -> String {
    match std::fs::read_to_string(root.join("RESTART_PROTOCOL.md")) {
        Err(e) => format!("❔ could not read RESTART_PROTOCOL.md: {e}"),
        Ok(t) => { let l: Vec<&str> = t.lines().skip_while(|l| !l.starts_with("## Pending")).take(40).collect(); if l.is_empty() { "❔ RESTART_PROTOCOL.md has no '## Pending'".into() } else { l.join("\n") } }
    }
}
const KEEP: usize = 20;
fn stamp(now: f64) -> String { at_runtime::replay::iso_naive(((now + 9.0 * 3600.0) * 1e6) as i64) }
/// The facts of now into .claude/checkpoints/latest.md (up to 20 copies with their time). What could not be read is written as such.
pub fn checkpoint(root: &Path, now: f64) -> Res<std::path::PathBuf> {
    let git = |a: &[&str]| ask(root, &[&["git"], a].concat(), 8).unwrap_or_else(|e| format!("❔ could not be read — {e}"));
    let status = ask(root, &["git", "status", "--short"], 8);
    let tree = match &status { Err(e) => format!("❔ could not be read — {e}"), Ok(s) if s.is_empty() => "✅ clean".into(), Ok(s) => format!("⚠️ not committed: {}\n```\n{}\n```", s.lines().count(), s.lines().take(40).collect::<Vec<_>>().join("\n")) };
    let recent = ask(root, &["/usr/bin/find", ".", "(", "-name", ".git", "-o", "-name", "target", "-o", "-name", "node_modules", "-o", "-path", "./data", "-o", "-path", "./.claude/checkpoints", ")", "-prune", "-o", "-type", "f", "(", "-name", "*.rs", "-o", "-name", "*.ts", "-o", "-name", "*.tsx", "-o", "-name", "*.js", "-o", "-name", "*.md", "-o", "-name", "*.yaml", ")", "-mmin", "-180", "-print"], 8)
        .map_or_else(|e| format!("❔ could not be read — {e}"), |o| if o.is_empty() { "(nothing)".into() } else { o.lines().take(25).collect::<Vec<_>>().join("\n") });
    let at = stamp(now);
    let md = format!("# 🔖 Session checkpoint — {} KST\n\n> To get the state of operation back at once after a compact or a restart. Not the conversation: facts from disk, git and the containers.\n\n## Containers (paper)\n{}\n\n## Git\n- branch `{}` · working folder: {tree}\n- latest commits:\n```\n{}\n```\n\n## Files changed in the last 180 minutes\n```\n{recent}\n```\n\n## RESTART_PROTOCOL — Pending\n{}\n\n## On starting again\n1. Read this and RESTART_PROTOCOL.md\n2. `rust/target/release/at-ops status` — the last line = the verdict\n3. If something is not committed, check whether it is unfinished work before going on\n",
        &at[..16].replace('T', " "), containers(root), git(&["rev-parse", "--abbrev-ref", "HEAD"]), git(&["log", "-10", "--oneline"]), pending(root));
    let d = root.join(".claude/checkpoints");
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    crate::replace(&d.join(format!("checkpoint_{}.md", at[..19].replace(['-', ':'], "").replace('T', "_"))), &md)?;
    crate::replace(&d.join("latest.md"), &md)?;
    let mut l: Vec<_> = crate::ls(&d)?.into_iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("checkpoint_"))).collect();
    l.sort();
    for p in &l[..l.len().saturating_sub(KEEP)] { std::fs::remove_file(p).map_err(|e| format!("{}: {e}", p.display()))? }
    Ok(d.join("latest.md"))
}
/// The text for a new session (up to 60 lines). None when there is no record yet.
pub fn opening(root: &Path) -> Res<Option<String>> {
    let p = root.join(".claude/checkpoints/latest.md");
    let t = match std::fs::read_to_string(&p) { Ok(t) => t, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(format!("{}: {e}", p.display())) };
    if t.trim().is_empty() { return Err(format!("{}: empty record", p.display())) }
    let l: Vec<&str> = t.lines().collect();
    Ok(Some(if l.len() > 60 { format!("{}\n... (all of it: .claude/checkpoints/latest.md)", l[..60].join("\n")) } else { t }))
}

/// One hook. Returns = exit code. A fault is 1 = the tool is not blocked, but the reason shows on the screen (12-27, user decision 28).
pub fn go(root: &Path, what: &str, input: &mut dyn Read) -> i32 {
    let r = (|| -> Res<()> {
        match what {
            "guard" => {
                let mut t = String::new();
                input.read_to_string(&mut t).map_err(|e| e.to_string())?;
                let d = serde_json::from_str(&t).map_err(|e| e.to_string())?;
                if let Some(why) = guard(&d)? { println!("{}", json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "ask", "permissionDecisionReason": format!("a switch to live or a changed sizing value: {why} — live, canary and sizing are always the user's decision (CLAUDE.md §0).")}})) }
            }
            "save" => println!("{}", checkpoint(root, crate::now_s())?.display()),
            "open" => if let Some(t) = opening(root)? { println!("{}", json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": t}})) },
            _ => return Err(format!("unknown hook {what} — guard · save · open")),
        }
        Ok(())
    })();
    match r { Ok(()) => 0, Err(e) if what == "guard" => { eprintln!("the hook that watches for a switch to live is broken — this edit or command was not checked: {e}"); 1 } Err(e) => { eprintln!("the hook that keeps the session record is broken ({what}): {e}"); 1 } }
}
