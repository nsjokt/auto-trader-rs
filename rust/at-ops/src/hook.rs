//! Claude Code 훅 둘. guard = live 전환·사이징 값을 바꾸려 하면 사용자에게 묻기(CLAUDE.md §0), checkpoint = 요약(compact) 전에 디스크·git·컨테이너의 사실을 남기고 새 세션에 넣기.
//! 연결 = .claude/settings.json → .claude/hooks/run.sh(실행 파일이 없을 때를 맡는다).
use crate::Res;
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

// ── live 전환 감시 ──
/// 줄 어디에 있어도 위험한 이름과, 줄 머리에서만 보는 이름(설명 글 속 낱말로 묻지 않게).
const ANY: [&str; 6] = ["CONFIRM_PRODUCTION", "initial_capital_usd", "capital_weight", "HEDGE_SHORT_MAX_LEVERAGE", "max_capital_usd", "base_capital_usd"];
/// 묶음 안({…})에도 적히는 이름. 값이 숫자일 때만 — Rust 구조체의 `seed: u64` 는 설정이 아니다.
const NUMBER: [&str; 2] = ["deploy_frac", "seed"];
const HEAD: [&str; 9] = ["leverage", "position_pct", "max_position_pct", "max_position_frac", "risk_pct", "deploy_frac", "max_notional_per_coin_usd", "max_concurrent", "fraction"];
/// 값 뒤의 설명은 값이 아니다.
fn value(l: &str) -> &str { l.char_indices().find(|(i, c)| *c == '#' && l[..*i].ends_with([' ', '\t'])).map_or(l, |(i, _)| &l[..i]).trim() }
/// 그 이름에 값을 주는 자리 모두 — 앞에 이름만 나온 자리(grep 이름 …)가 뒤를 가리지 않게.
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
/// 위험한 줄을 적힌 순서대로. 집합으로 모으면 같은 줄이 둘일 때(지갑 5000 두 개) 하나를 바꿔도 같아 보인다.
fn lines(t: &str) -> Vec<String> {
    let (mut out, mut section) = (vec![], "");
    for l in t.lines() {
        if let Some((k, _)) = l.split_once(':').filter(|(k, _)| !k.is_empty() && !l.starts_with('#') && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) { section = k }
        if risky(section, l) { out.push(format!("{section}: {}", value(l))); }
    }
    out
}
/// 셸로 설정을 고치는가 — 고친 뒤의 글을 미리 알 수 없으므로 config.yaml 과 .env(운영 모드가 여기 있다)에 쓰는 명령은 아는 대로 모두 묻는다: sed·perl 의 제자리 고침, 넘겨쓰기, tee·cp·mv·git 되돌리기, 스크립트의 쓰기.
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
        // 옮기는 명령은 첫 자리(가져오는 곳)만 읽기다. 뒤에 무엇이 붙어도(2>/dev/null·주석) 두 번째부터는 쓰는 곳으로 본다. mv 는 첫 자리도 없앤다
        let copied = |l: &[&str], from: usize| cmd(l).is_some_and(|i| w[i + 1..].iter().filter(|x| !x.starts_with('-')).skip(from).any(|x| cfg(x)));
        let here = cmd(&["cp", "mv", "install", "ln", "rsync"]).is_some_and(|i| w[i + 1..].iter().any(|x| cfg(x)) && w[i + 1..].iter().any(|x| ["." , "./"].contains(x)));
        over || here || copied(&["cp", "install", "ln", "rsync"], 1) || copied(&["mv", "tee", "truncate", "dd"], 0)
            || w.iter().any(|x| cfg(x)) && (cmd(&["sed", "gsed", "perl", "ruby", "awk", "gawk"]).is_some() && inplace || cmd(&["git"]).is_some() && cmd(&["checkout", "restore", "apply"]).is_some())
    });
    let python = |b: &str| b.strip_prefix("python").is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'));
    let script = c.split(|x: char| x.is_whitespace() || ";|&".contains(x)).any(|w| { let b = base(w); python(&b) || ["node", "nodejs", "ts-node", "tsx", "bun", "deno", "ruby", "perl"].contains(&b.as_str()) })
        && c.split(|x: char| x.is_whitespace() || "'\"(),;`".contains(x)).any(&cfg)
        && (c.match_indices("write").any(|(i, _)| !c[..i].ends_with(|x: char| x.is_alphanumeric())) || ["'w'", "\"w\"", "'a'", "\"a\"", "'r+'", "\"r+\"", "dump("].iter().any(|w| c.contains(w)));
    (written || script).then(|| "셸로 config.yaml·.env 를 고침(무엇이 바뀌는지 미리 알 수 없음)".into())
}
/// 물어야 할 까닭. 없으면 None. 편집은 앞뒤 파일 전체를 견줘 위험한 줄이 달라질 때만(문맥으로 따라온 같은 줄은 지나간다).
pub fn guard(d: &Value) -> Res<Option<String>> {
    let (tool, i) = (d["tool_name"].as_str().ok_or("tool_name 없음")?, d["tool_input"].as_object().ok_or("tool_input 이 묶음이 아님")?);
    let s = |v: &Value, k: &str| v[k].as_str().map(String::from).ok_or_else(|| format!("{tool}: {k} 없음"));
    let input = &d["tool_input"];
    if tool == "Bash" { return Ok(shell(&s(input, "command")?)) }
    if !["Edit", "MultiEdit", "Write"].contains(&tool) { return Ok(None) }
    let mut old = match i.get("file_path").and_then(Value::as_str).map(std::fs::read) {
        Some(Ok(b)) => String::from_utf8_lossy(&b).into_owned(),
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("고칠 파일을 못 읽음: {e}")),
        _ => String::new(),      // 새 파일
    };
    let mut new = old.clone();
    if tool == "Write" { new = s(input, "content")? } else {
        let l = if tool == "MultiEdit" { input["edits"].as_array().cloned().ok_or("edits 없음")? } else { vec![input.clone()] };
        for e in &l {
            let (a, b) = (s(e, "old_string")?, s(e, "new_string")?);
            if !a.is_empty() && new.contains(&a) { new = if e["replace_all"] == true { new.replace(&a, &b) } else { new.replacen(&a, &b, 1) } }
            else { old += &format!("\n{a}"); new += &format!("\n{b}") }      // 파일에서 못 찾은 조각은 조각끼리 견준다
        }
    }
    let (a, b) = (lines(&old), lines(&new));
    if a == b { return Ok(None) }
    let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();      // 처음 달라지는 줄을 보인다
    let at = |l: &[String]| l.get(same).cloned().unwrap_or("(없음)".into());
    Ok(Some(format!("{} → {}", at(&a), at(&b)).chars().take(200).collect()))
}

// ── 세션 기록 ──
/// 밖의 명령 하나. 매달리면 끊는다 — 훅이 세션을 붙잡지 않게(도커가 멈춘 날).
fn ask(root: &Path, c: &[&str], s: u64) -> Res<String> {
    let mut p = Command::new(c[0]).args(&c[1..]).current_dir(root).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("{}: {e}", c[0]))?;
    let (mut o, mut e) = (p.stdout.take().ok_or("출력 없음")?, p.stderr.take().ok_or("출력 없음")?);
    let err = std::thread::spawn(move || { let mut b = vec![]; e.read_to_end(&mut b).map(|_| b) });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let mut b = vec![]; let r = o.read_to_end(&mut b).map(|_| b); tx.send(r).ok(); });      // 받는 쪽이 이미 떠났으면 버린다
    let Ok(out) = rx.recv_timeout(Duration::from_secs(s)) else {
        p.kill().and_then(|_| p.wait()).map_err(|x| format!("{}: {s}초 동안 답이 없는데 끊지도 못함: {x}", c[0]))?;
        return Err(format!("{}: {s}초 동안 답이 없음", c[0]))
    };
    let (st, out) = (p.wait().map_err(|x| x.to_string())?, out.map_err(|x| x.to_string())?);
    if st.success() { return Ok(String::from_utf8_lossy(&out).trim_end().to_string()) }
    let b = err.join().map_err(|_| "오류 출력을 못 읽음")?.map_err(|x| x.to_string())?;
    Err(format!("{} {st}: {}", c[0], String::from_utf8_lossy(&b).trim().chars().take(200).collect::<String>()))
}
fn containers(root: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let exe = ["/usr/local/bin/docker".to_string(), "/opt/homebrew/bin/docker".into(), format!("{home}/.orbstack/bin/docker"), "/usr/bin/docker".into()].into_iter().find(|p| Path::new(p).exists()).unwrap_or("docker".into());      // 훅의 PATH 는 짧다
    match ask(root, &[&exe, "ps", "-a", "--filter", "label=com.docker.compose.project=autotrader-prod", "--format", "{{.Label \"com.docker.compose.service\"}}: {{.Status}}"], 5) {
        Err(e) => format!("❔ 컨테이너 상태를 못 읽음 — {e}"),
        Ok(o) if o.is_empty() => "⚠️ autotrader-prod 컨테이너가 하나도 없음".into(),
        Ok(o) => { let mut l: Vec<&str> = o.lines().collect(); l.sort_unstable(); format!("🐳 {}", l.join(" | ")) }
    }
}
fn pending(root: &Path) -> String {
    match std::fs::read_to_string(root.join("RESTART_PROTOCOL.md")) {
        Err(e) => format!("❔ RESTART_PROTOCOL.md 를 못 읽음: {e}"),
        Ok(t) => { let l: Vec<&str> = t.lines().skip_while(|l| !l.starts_with("## Pending")).take(40).collect(); if l.is_empty() { "❔ RESTART_PROTOCOL.md 에 '## Pending' 이 없음".into() } else { l.join("\n") } }
    }
}
const KEEP: usize = 20;
fn stamp(now: f64) -> String { at_runtime::replay::iso_naive(((now + 9.0 * 3600.0) * 1e6) as i64) }
/// 지금의 사실을 .claude/checkpoints/latest.md 에(때를 붙인 사본은 20개까지). 못 읽은 것은 못 읽었다고 적는다.
pub fn checkpoint(root: &Path, now: f64) -> Res<std::path::PathBuf> {
    let git = |a: &[&str]| ask(root, &[&["git"], a].concat(), 8).unwrap_or_else(|e| format!("❔ 못 읽음 — {e}"));
    let status = ask(root, &["git", "status", "--short"], 8);
    let tree = match &status { Err(e) => format!("❔ 못 읽음 — {e}"), Ok(s) if s.is_empty() => "✅ 깨끗함".into(), Ok(s) => format!("⚠️ 커밋 안 된 것 {}개\n```\n{}\n```", s.lines().count(), s.lines().take(40).collect::<Vec<_>>().join("\n")) };
    let recent = ask(root, &["/usr/bin/find", ".", "(", "-name", ".git", "-o", "-name", "target", "-o", "-name", "node_modules", "-o", "-path", "./data", "-o", "-path", "./.claude/checkpoints", ")", "-prune", "-o", "-type", "f", "(", "-name", "*.rs", "-o", "-name", "*.ts", "-o", "-name", "*.tsx", "-o", "-name", "*.js", "-o", "-name", "*.md", "-o", "-name", "*.yaml", ")", "-mmin", "-180", "-print"], 8)
        .map_or_else(|e| format!("❔ 못 읽음 — {e}"), |o| if o.is_empty() { "(없음)".into() } else { o.lines().take(25).collect::<Vec<_>>().join("\n") });
    let at = stamp(now);
    let md = format!("# 🔖 세션 체크포인트 — {} KST\n\n> 요약(compact)·재시작 뒤 운영 상태를 바로 되찾는 글. 대화 내용이 아니라 디스크·git·컨테이너의 사실이다.\n\n## 컨테이너 (paper)\n{}\n\n## Git\n- 가지 `{}` · 작업 폴더: {tree}\n- 최근 커밋:\n```\n{}\n```\n\n## 최근 180분에 바뀐 파일\n```\n{recent}\n```\n\n## RESTART_PROTOCOL — Pending\n{}\n\n## 다시 시작할 때\n1. 이 글과 RESTART_PROTOCOL.md 를 읽는다\n2. `rust/target/release/at-ops status` — 마지막 줄 = 판정\n3. 커밋 안 된 것이 있으면 하다 만 일인지 확인한 뒤 잇는다\n",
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
/// 새 세션에 넣을 글(60줄까지). 기록이 아직 없으면 None.
pub fn opening(root: &Path) -> Res<Option<String>> {
    let p = root.join(".claude/checkpoints/latest.md");
    let t = match std::fs::read_to_string(&p) { Ok(t) => t, Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None), Err(e) => return Err(format!("{}: {e}", p.display())) };
    if t.trim().is_empty() { return Err(format!("{}: 빈 기록", p.display())) }
    let l: Vec<&str> = t.lines().collect();
    Ok(Some(if l.len() > 60 { format!("{}\n... (전체는 .claude/checkpoints/latest.md)", l[..60].join("\n")) } else { t }))
}

/// 훅 하나. 반환 = 종료 코드. 고장은 1 = 도구를 막지 않되 까닭이 화면에 보인다(12-27 사용자 결정 28).
pub fn go(root: &Path, what: &str, input: &mut dyn Read) -> i32 {
    let r = (|| -> Res<()> {
        match what {
            "guard" => {
                let mut t = String::new();
                input.read_to_string(&mut t).map_err(|e| e.to_string())?;
                let d = serde_json::from_str(&t).map_err(|e| e.to_string())?;
                if let Some(why) = guard(&d)? { println!("{}", json!({"hookSpecificOutput": {"hookEventName": "PreToolUse", "permissionDecision": "ask", "permissionDecisionReason": format!("live 전환·사이징 값 변경 감지: {why} — live/canary/사이징 = 항상 사용자 결정(CLAUDE.md §0).")}})) }
            }
            "save" => println!("{}", checkpoint(root, crate::now_s())?.display()),
            "open" => if let Some(t) = opening(root)? { println!("{}", json!({"hookSpecificOutput": {"hookEventName": "SessionStart", "additionalContext": t}})) },
            _ => return Err(format!("모르는 훅 {what} — guard · save · open")),
        }
        Ok(())
    })();
    match r { Ok(()) => 0, Err(e) if what == "guard" => { eprintln!("live 전환 감시 훅 고장 — 이번 편집·명령은 검사하지 못함: {e}"); 1 } Err(e) => { eprintln!("세션 기록 훅 고장({what}): {e}"); 1 } }
}
