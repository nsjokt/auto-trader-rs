//! 집 규칙 — 코드가 어기면 여기서 걸린다. 파이썬 시험(test_no_symbols_in_strategy · test_guard_policy_structure · test_config_runtime_consistency)이 지키던 것.
use at_runtime::perp::HEDGE_SHORT_MAX_LEVERAGE;
use serde_json::Value;
use std::{collections::BTreeSet, fs, path::{Path, PathBuf}};

fn root() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../..") }
fn config() -> Value { at_runtime::yaml::config(&root().join("config.yaml")).unwrap() }
/// 전략 파일 = 설정을 번역하는 층(spec·boot·inputs, registry = per-strategy config translation and registration)과 묶음(lib)을 뺀 것.
fn strategies() -> Vec<(String, String)> {
    let mut l = vec![];
    let mut dirs = vec![root().join("rust/at-engines/src"), root().join("rust/at-lab/src/candidates")];
    while let Some(d) = dirs.pop() {
        for p in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            let n = p.file_name().unwrap().to_string_lossy().to_string();
            if p.is_dir() { dirs.push(p) } else if n.ends_with(".rs") && !["spec.rs", "boot.rs", "inputs.rs", "lib.rs", "registry.rs"].contains(&n.as_str()) { l.push((n, fs::read_to_string(&p).unwrap())) }
        }
    }
    let private = root().join("rust/at-engines/src/private").is_dir();
    let least = if private { 12 } else { 3 };      // the public copy: two engine files and the (empty) candidate list
    assert!(l.len() >= least && (!private || l.iter().any(|x| x.1.contains("static IT: Candidate"))) && l.iter().any(|x| x.0 == "directional.rs"), "no strategy file found {}", l.len());
    l
}
/// Strategy files put into strategies/ (M107 step 4) — private/ too. No folder = none.
fn plugins() -> Vec<(String, String)> {
    at_pine::plugins::files(&root().join("strategies"), true).unwrap().into_iter().filter(|f| at_pine::plugins::is_pine(&f.0)).map(|(n, p)| (n, String::from_utf8_lossy(&fs::read(p).unwrap_or_default()).into_owned())).collect()      // an unreadable file is refused by the build
}
fn symbols(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => for (k, v) in m {
            match v {
                Value::Array(a) if k == "coins" => out.extend(a.iter().filter_map(|x| x.as_str()).map(str::to_uppercase)),
                Value::String(s) if k.ends_with("_symbol") || k.ends_with("_coin") => { out.insert(s.to_uppercase()); }
                _ => symbols(v, out),
            }
        },
        Value::Array(a) => a.iter().for_each(|x| symbols(x, out)),
        _ => {}
    }
}

/// 전략과 종목은 별개(12-16 사용자): 종목은 config 에서만.
#[test]
fn no_symbol_in_strategy_code() {
    let mut s = BTreeSet::new();
    symbols(&config(), &mut s);
    s.extend(s.iter().map(|c| format!("{c}USDT")).collect::<Vec<_>>());
    let need: &[&str] = if cfg!(private) { &["BTC", "ETH", "SOL", "BTCUSDT", "SPY", "TLT"] } else { &["BTC", "ETH", "BTCUSDT"] };      // the public config lists the example strategy's coins only
    for x in need { assert!(s.contains(*x), "could not read {x} from the config — the test runs idle") }
    let mut l = strategies();
    l.extend(plugins());      // the build refuses only what looks like a symbol or stands in a symbol's place; here also a bare "BTC"
    let named = |n: &str, t: &str| t.lines().enumerate().flat_map(|(i, l)| {
        let l = l.split("//").next().unwrap();
        s.iter().filter(|x| l.contains(&format!("\"{x}\"")) || n.ends_with(".pine") && l.contains(&format!("'{x}'"))).map(|x| format!("{n}:{} {x}", i + 1)).collect::<Vec<_>>()
    }).collect::<Vec<_>>();
    assert_eq!(named("a.pine", "x = 'BTC'\n// 'BTC'\ny = \"ETH\""), ["a.pine:1 BTC", "a.pine:3 ETH"]);
    let bad: Vec<String> = l.iter().flat_map(|(n, t)| named(n, t)).collect();
    assert!(bad.is_empty(), "a symbol in strategy code — move it to the config: {bad:?}");
}

/// 후보 파일(M104.1)은 신호만 쓴다: 체결·비용·파일 읽기는 at-lab 의 공용 코드가 한다.
#[test]
fn candidates_only_make_signals() {
    let (mut l, mut dirs): (Vec<(String, String)>, _) = (vec![], vec![root().join("rust/at-lab/src/candidates")]);      // private/ too (M107.2)
    while let Some(d) = dirs.pop() { for p in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) { if p.is_dir() { dirs.push(p) } else if !p.ends_with("mod.rs") { l.push((p.file_name().unwrap().to_string_lossy().into(), fs::read_to_string(&p).unwrap())) } } }
    assert!(l.len() >= if root().join("rust/at-lab/src/candidates/private").is_dir() { 3 } else { 0 }, "no candidate file found {}", l.len());      // the public copy ships no candidate; the self-check below still bites
    let bad = |n: &str, t: &str| -> Vec<String> { ["std::fs", "File::", "at_runtime", "at_engines", "at_ops", "load(", "simulate(", "cost", "Trade", "USDT"].iter().filter(|w| t.lines().any(|l| l.split("//").next().unwrap().contains(*w))).map(|w| format!("{n}: {w}")).collect() };
    assert_eq!(bad("x", "let a = load(p); // cost"), ["x: load("]);
    let found: Vec<String> = l.iter().flat_map(|(n, t)| bad(n, t)).collect();
    assert!(found.is_empty(), "{found:?}");
}

/// 전략은 판단만 한다: 원장·주문 저장소를 직접 열지 않는다.
#[test]
fn strategies_never_write_the_ledger() {
    let bad: Vec<String> = strategies().iter().flat_map(|(n, t)| ["rusqlite", "INSERT INTO", "UPDATE ", "trades.db"].iter().filter(|w| t.contains(*w)).map(|w| format!("{n}: {w}")).collect::<Vec<_>>()).collect();
    assert!(bad.is_empty(), "{bad:?}");
}

/// 모의매매만 · 배율 1(the short leg of a hedge strategy up to 2). 올리는 것은 사용자 결정이다.
#[test]
fn paper_only_and_leverage_one() {
    assert_eq!(HEDGE_SHORT_MAX_LEVERAGE, 2);
    let c = config();
    assert_eq!(c["mode"], "paper");
    fn walk(at: &str, v: &Value, hedged: &[String], bad: &mut Vec<String>) {
        if let Value::Object(m) = v {
            for (k, v) in m {
                let cap = if hedged.iter().any(|h| at.starts_with(h.as_str())) || at == ".funding" { 2.0 } else { 1.0 };      // funding = 11-25 에 지운 엔진의 남은 설정(명세가 거부한다)
                if k.ends_with("leverage") && v.as_f64().is_some_and(|x| x > cap) { bad.push(format!("{at}.{k} = {v}")) }
                walk(&format!("{at}.{k}"), v, hedged, bad);
            }
        }
    }
    let mut bad = vec![];
    walk("", &c, &hedged_sections(), &mut bad);
    assert!(bad.is_empty(), "{bad:?}");
}
/// `.<section>` of every strategy with a hedge leg (more than one leg) — its short leg may use up to 2x.
pub fn hedged_sections() -> Vec<String> { at_engines::registry::strategies().iter().filter(|s| s.decl.hedge()).map(|s| format!(".{}", s.section())).collect() }

/// 실패를 버리는 말(`let _ =` · `.ok();` · `Err(_) =>`)에는 그 줄에 까닭(`// `)이 있어야 한다(12-26 사용자: 모든 호출의 결과값을 확인한다).
/// shortcut: 글자로만 본다 — `unwrap_or` 류는 멀쩡한 자리가 많아 못 잡는다, 그쪽은 검수가 본다.
#[test]
fn a_dropped_failure_says_why() {
    let mut l = vec![];
    let mut dirs: Vec<PathBuf> = fs::read_dir(root().join("rust")).unwrap().map(|e| e.unwrap().path().join("src")).filter(|d| d.is_dir() && !LATER.iter().any(|c| d.ends_with(format!("{c}/src")))).collect();
    assert!(dirs.len() + LATER.len() >= 10, "no crate found {dirs:?}");
    while let Some(d) = dirs.pop() {
        for p in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            if p.is_dir() { dirs.push(p) } else if p.extension().is_some_and(|x| x == "rs") { l.push(p) }
        }
    }
    let bad: Vec<String> = l.iter().flat_map(|p| dropped(&fs::read_to_string(p).unwrap()).into_iter().map(|n| format!("{}:{n}", p.strip_prefix(root().join("rust")).unwrap_or(p).display())).collect::<Vec<_>>()).collect();
    assert!(bad.is_empty(), "a failure thrown away without a reason in {} places:\n{}", bad.len(), bad.join("\n"));
    assert_eq!(dropped("let _ = f();\nf().ok();\nlet x = f().ok();\nmatch f() { Ok(_) => 1, Err(_) => 0 }\nlet _ = f(); // reason\n// let _ = comment\n\"https://a\"; f().ok();\n"), [1, 2, 4, 7]);
}
/// 아직 합치지 않은 담당의 크레이트 — 합칠 때 하나씩 지운다(비어야 끝난 것이다).
const LATER: [&str; 0] = [];
fn dropped(t: &str) -> Vec<usize> {
    t.lines().enumerate().filter(|(_, l)| !l.trim_start().starts_with("//") && !l.contains("// ") && (l.contains("let _ =") || l.contains("Err(_) =>") || (l.contains(".ok();") && !l.contains("let ")))).map(|(i, _)| i + 1).collect()
}

/// 설정의 칸 이름은 모두 코드에 있다 — 잘못 쓴 이름은 조용히 기본값이 되고, 안 읽는 칸은 켜져 있다고 읽힌다(12-27 검수 9: 없는 '청산 20번 실패' 탈출구).
#[test]
fn every_setting_is_read_by_the_code() {
    let mut src = String::new();
    let mut dirs = vec![root().join("rust")];
    while let Some(d) = dirs.pop() {
        for p in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
            let n = p.file_name().unwrap().to_string_lossy().to_string();
            if p.is_dir() { if !["target", "tests"].contains(&n.as_str()) { dirs.push(p) } } else if n.ends_with(".rs") { src += &fs::read_to_string(&p).unwrap() }
        }
    }
    fn walk(v: &Value, at: &str, src: &str, bad: &mut Vec<String>) {
        match v {
            Value::Object(m) => for (k, v) in m { let at = format!("{at}.{k}"); if !at.starts_with(".strategy_weights.") && !src.contains(&format!("\"{k}\"")) && !src.contains(&format!("{k}:")) && !src.contains(&format!("// modifiers.{k}")) { bad.push(at) } else { walk(v, &at, src, bad) } },
            Value::Array(a) => a.iter().for_each(|x| walk(x, at, src, bad)),
            _ => {}
        }
    }
    let mut bad = vec![];      // "// modifiers.…" = 코드 상수로 둔 값, 설정과 같은지는 at-runtime tests/desk.rs 가 본다
    walk(&config(), "", &src, &mut bad);      // 비중 칸의 이름은 spec.rs 가 따로 본다(tests/spec.rs)
    assert!(bad.is_empty(), "config that nobody reads: {bad:?}");
    let Ok(t) = fs::read_to_string(root().join("RESTART_PROTOCOL.md")) else { assert!(!root().join("rust/at-engines/src/private").exists(), "RESTART_PROTOCOL.md unreadable"); return };      // the operating notes are not in the public copy
    let gone: Vec<&str> = t.split(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c))).filter(|w| ["scripts/", "core/", "tests/unit/", "engines/"].iter().any(|d| w.starts_with(d)) && w.ends_with(".py") && !root().join(w).exists()).collect();
    assert!(gone.is_empty(), "RESTART_PROTOCOL.md points at files that do not exist: {gone:?}");
}
