//! TradingView 공개 스크립트 페이지에 실린 Pine 소스 받기. 페이지 한 장만 묻는다.
//! 소스가 페이지에 없으면 '못 받음' 이다 — 뒤쪽 주소(pine-facade)는 robots.txt 가 누구에게나 닫아 두었으므로 부르지 않는다.
use crate::Res;
use at_jobs::web::Get;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MARK: &str = "@version=";

/// 스크립트 페이지 주소 → 'AbCd1234-Some-Name'. 다른 사이트·다른 페이지는 거부.
pub fn slug(url: &str) -> Res<String> {
    let bad = || format!("{url}: not the address of a TradingView script page (https://www.tradingview.com/script/…)");
    let (host, path) = url.strip_prefix("https://").and_then(|r| r.split_once('/')).ok_or_else(bad)?;
    let s = path.strip_prefix("script/").ok_or_else(bad)?.split(['/', '?', '#']).next().unwrap_or("");
    if !(host == "tradingview.com" || host.ends_with(".tradingview.com")) || s.is_empty() || !s.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_%".contains(&c)) { return Err(bad()) }
    Ok(s.into())
}

/// i 를 감싼 큰따옴표 문자열을 푼 것. 따옴표 앞의 \ 가 짝수면 진짜 따옴표다.
fn unquote(t: &str, i: usize) -> Option<String> {
    let real = |q: &usize| t[..*q].bytes().rev().take_while(|c| *c == b'\\').count() % 2 == 0;
    let a = t[..i].rmatch_indices('"').map(|x| x.0).find(real)?;
    let z = t[i..].match_indices('"').map(|x| i + x.0).find(real)?;
    serde_json::from_str(&t[a..=z]).ok()
}
/// 글 전체가 스크립트인가: 판 표시 줄까지는 주석뿐이고, 뒤에 선언이 있다. 설명 글에 섞인 코드 조각은 아니다.
fn whole(s: &str) -> bool {
    let mut l = s.lines().map(str::trim_start).skip_while(|l| l.is_empty() || l.starts_with("//") && !l.contains(MARK));
    l.next().is_some_and(|l| l.starts_with("//")) && l.any(|l| ["indicator(", "strategy(", "study(", "library("].iter().any(|w| l.starts_with(w)))
}
/// 소스는 JSON 문자열 하나를 통째로 차지하고, 그 JSON 이 다시 문자열 안에 들어 있기도 하다.
fn dig(t: &str, deep: usize, out: &mut BTreeSet<String>) {
    for s in t.match_indices(MARK).filter_map(|x| unquote(t, x.0)) { if whole(&s) { out.insert(s); } else if deep > 0 { dig(&s, deep - 1, out) } }
}
/// 페이지에 실린 소스 전체.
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

/// 받아서 results/pine/<이름>.pine 으로.
pub fn save(root: &Path, slug: &str, get: Get) -> Res<PathBuf> {
    std::thread::sleep(Duration::from_secs(2));      // 여러 개를 이어 받아도 요청 사이가 2초를 넘게
    let url = format!("https://www.tradingview.com/script/{slug}/");
    let (code, body) = get(&url)?;
    if code != 200 { return Err(format!("not received: {url} HTTP {code}")) }
    let text = source(&body).map_err(|e| format!("{url}: {e}"))?;
    let f = root.join(format!("results/pine/{slug}.pine"));
    std::fs::create_dir_all(root.join("results/pine")).map_err(|e| format!("{}: {e}", f.display()))?;
    at_ops::replace(&f, &text)?;
    Ok(f)
}
