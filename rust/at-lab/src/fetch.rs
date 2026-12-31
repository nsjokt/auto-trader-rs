//! Gets the Pine source shown on a public TradingView script page. Asks for that one page only.
//! When the source is not on the page it is 'not received' — the address behind it (pine-facade) is closed to everyone by robots.txt, so it is not called.
use crate::Res;
use at_jobs::web::Get;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MARK: &str = "@version=";

/// Address of a script page → 'AbCd1234-Some-Name'. Other sites and other pages are refused.
pub fn slug(url: &str) -> Res<String> {
    let bad = || format!("{url}: not the address of a TradingView script page (https://www.tradingview.com/script/…)");
    let (host, path) = url.strip_prefix("https://").and_then(|r| r.split_once('/')).ok_or_else(bad)?;
    let s = path.strip_prefix("script/").ok_or_else(bad)?.split(['/', '?', '#']).next().unwrap_or("");
    if !(host == "tradingview.com" || host.ends_with(".tradingview.com")) || s.is_empty() || !s.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_%".contains(&c)) { return Err(bad()) }
    Ok(s.into())
}

/// The double-quoted string around i, unescaped. A quote with an even number of \ before it is a real one.
fn unquote(t: &str, i: usize) -> Option<String> {
    let real = |q: &usize| t[..*q].bytes().rev().take_while(|c| *c == b'\\').count() % 2 == 0;
    let a = t[..i].rmatch_indices('"').map(|x| x.0).find(real)?;
    let z = t[i..].match_indices('"').map(|x| i + x.0).find(real)?;
    serde_json::from_str(&t[a..=z]).ok()
}
/// Is the whole text a script: only comments up to the version line, and a declaration after it. A piece of code inside a description is not.
fn whole(s: &str) -> bool {
    let mut l = s.lines().map(str::trim_start).skip_while(|l| l.is_empty() || l.starts_with("//") && !l.contains(MARK));
    l.next().is_some_and(|l| l.starts_with("//")) && l.any(|l| ["indicator(", "strategy(", "study(", "library("].iter().any(|w| l.starts_with(w)))
}
/// The source fills one whole JSON string, and that JSON may itself sit inside a string.
fn dig(t: &str, deep: usize, out: &mut BTreeSet<String>) {
    for s in t.match_indices(MARK).filter_map(|x| unquote(t, x.0)) { if whole(&s) { out.insert(s); } else if deep > 0 { dig(&s, deep - 1, out) } }
}
/// The whole source shown on the page.
pub fn source(html: &str) -> Res<String> {
    let mut found = BTreeSet::new();
    dig(html, 2, &mut found);
    let mut l = found.into_iter();
    match (l.next(), l.next()) {
        (Some(s), None) => Ok(s.replace("\r\n", "\n")),
        (None, _) => Err("not received: the page does not carry the source — for a protected or invite-only script this is the end (no way around it is taken). For an open script, copy the source from the screen into a file".into()),
        _ => Err("not received: the page carries two or more different sources, so which one is meant is unknown".into()),
    }
}

/// Fetches it into results/pine/<name>.pine.
pub fn save(root: &Path, slug: &str, get: Get) -> Res<PathBuf> {
    std::thread::sleep(Duration::from_secs(2));      // when several are fetched in a row, more than 2 seconds lie between the requests
    let url = format!("https://www.tradingview.com/script/{slug}/");
    let (code, body) = get(&url)?;
    if code != 200 { return Err(format!("not received: {url} HTTP {code}")) }
    let text = source(&body).map_err(|e| format!("{url}: {e}"))?;
    let f = root.join(format!("results/pine/{slug}.pine"));
    std::fs::create_dir_all(root.join("results/pine")).map_err(|e| format!("{}: {e}", f.display()))?;
    at_ops::replace(&f, &text)?;
    Ok(f)
}
