//! SNS 장부(M66)의 입력 — Bluesky 공개 검색, 로그인 없이 검색어마다 첫 장(최대 100)만. 고르는 규칙은 등록 때 그대로(scripts/live_judge/social.py):
//! 코인마다 두 검색어 → 판단 전 4시간(가득 찬 검색어가 있으면 모두가 덮는 창으로 좁힘) → 이름·캐시태그가 있는 글만 → 같은 본문 하나 · 작성자당 2개 → 반응 있는 상위 10 + 그 밖의 최신 10.
use super::collect::{cut, text, ws, Fetch};
use super::js::{self, round, J};
use super::sha256;
use crate::{obj, Res};
use at_runtime::replay::iso_utc;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const QUERIES: [(&str, [&str; 2]); 3] = [("BTC", ["bitcoin", "$BTC"]), ("ETH", ["ethereum", "$ETH"]), ("SOL", ["solana", "$SOL"])];
const PAGE: usize = 100;
const WINDOW: i64 = 4 * 3_600_000_000;

fn rules() -> J {
    obj! {"queries" => J::Obj(QUERIES.iter().map(|(c, q)| (c.to_string(), q.to_vec().into())).collect()), "mention" => obj! {"BTC" => r"bitcoin|\bbtc\b", "ETH" => r"ethereum|\$eth\b", "SOL" => r"solana|\$sol\b"},
        "window_h" => 4i64, "top_n" => 10i64, "latest_n" => 10i64, "text_max" => 200i64, "page" => PAGE as i64, "author_cap" => 2i64, "indexed_le_asof" => true, "version" => "2026-12-18"}
}

/// 대소문자를 뭉갠 글자(파이썬 re.I 와 같게 — 모양만 다른 네 글자 포함).
fn fold(c: char) -> char { match c { 'İ' | 'ı' => 'i', 'ſ' => 's', '\u{212a}' => 'k', c => { let mut l = c.to_lowercase(); match (l.next(), l.next()) { (Some(x), None) => x, _ => c } } } }
/// 낱말 글자(\w). shortcut: 결합 모음 부호는 파이썬에선 낱말 글자가 아니다 — btc 바로 옆에 그런 부호가 붙은 글만 갈린다.
fn word(c: char) -> bool { c == '_' || c.is_alphanumeric() }
/// 낱말이 그 자리에 있나. edge = 앞·뒤가 낱말 경계여야 하나.
fn has(t: &[char], w: &str, before: bool, after: bool) -> bool {
    let w: Vec<char> = w.chars().collect();
    t.windows(w.len()).enumerate().any(|(i, x)| x == w && (!before || i == 0 || !word(t[i - 1])) && (!after || t.get(i + w.len()).is_none_or(|c| !word(*c))))
}
pub fn mentions(coin: &str, text: &str) -> bool {
    let t: Vec<char> = text.chars().map(fold).collect();
    match coin { "BTC" => has(&t, "bitcoin", false, false) || has(&t, "btc", true, true), "ETH" => has(&t, "ethereum", false, false) || has(&t, "$eth", false, true), _ => has(&t, "solana", false, false) || has(&t, "$sol", false, true) }
}

/// 유니코드 십진 숫자의 0 자리들(파이썬 3.11 · 유니코드 14).
const ZEROS: [u32; 66] = [0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6, 0xe50, 0xed0, 0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0,
    0xa9f0, 0xaa50, 0xabf0, 0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0, 0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x16a60, 0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e950, 0x1fbf0];
/// 같은 글인지 견줄 모양: 소문자, 주소와 숫자·구두점을 빼고 낱말만.
pub fn norm(text: &str) -> String {
    let low = text.to_lowercase();
    let mut o = String::new();
    for run in low.split_inclusive(ws) {
        let r: Vec<char> = run.chars().filter(|c| !ws(*c)).collect();
        let f: Vec<char> = r.iter().map(|c| fold(*c)).collect();
        let starts = |i: usize, w: &str| w.chars().enumerate().all(|(k, c)| f.get(i + k) == Some(&c));
        // https?://\S+ 또는 낱말 경계에서 시작해 .com 같은 것이 뒤에 있는 덩어리 → 그 자리부터 끝까지 지운다
        let last = (0..f.len()).rev().find(|i| ["com", "co", "io", "pro", "xyz", "net", "org", "ly", "me"].iter().any(|t| f[*i] == '.' && starts(i + 1, t)));
        let url = |i: usize| [("http://", 7), ("https://", 8)].iter().any(|(w, n)| starts(i, w) && f.len() > i + n) || last.is_some_and(|l| l > i) && word(r[i]) != (i > 0 && word(r[i - 1]));
        let end = (0..r.len()).find(|i| url(*i)).unwrap_or(r.len());
        o.extend(r[..end].iter().map(|c| if ".,:%$+-".contains(*c) || ZEROS.iter().any(|z| (*z..z + 10).contains(&(*c as u32))) { ' ' } else { *c }));
        o.push(' ');
    }
    o.split(ws).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ")
}

/// ISO 시각(시간대 필수) → UTC µs. shortcut: 구분자 없는 꼴(20261211T…)은 못 읽는 글로 친다 — Bluesky 는 쓰지 않는다.
pub fn when(s: &str) -> Option<i64> {
    let s = s.replace('Z', "+00:00");
    let (b, z) = s.split_at_checked(s.get(10..)?.rfind(['+', '-'])? + 10)?;
    let num = |x: &str, n: usize| (x.len() == n && x.bytes().all(|b| b.is_ascii_digit())).then(|| x.parse::<i64>().unwrap());
    let hms = |x: &str| -> Option<i64> {
        let (x, frac) = x.split_once('.').unwrap_or((x, ""));
        if !frac.bytes().all(|b| b.is_ascii_digit()) { return None }
        let p: Vec<&str> = x.split(':').collect();
        let v = p.iter().map(|q| num(q, 2)).collect::<Option<Vec<_>>>()?;
        if !(2..=3).contains(&v.len()) || v[0] > 23 || v[1..].iter().any(|q| *q > 59) || !frac.is_empty() && v.len() < 3 { return None }
        let us = if frac.is_empty() { 0 } else { format!("{:0<6}", &frac[..frac.len().min(6)]).parse::<i64>().ok()? };
        Some((v[0] * 3600 + v[1] * 60 + v.get(2).unwrap_or(&0)) * 1_000_000 + us)
    };
    let (y, m, d) = (num(b.get(..4)?, 4)?, num(b.get(5..7)?, 2)?, num(b.get(8..10)?, 2)?);
    let day = at_data::calendar::day(y, m, d);
    if y < 1 || at_data::calendar::iso(day) != b.get(..10)? || !b.is_char_boundary(11) { return None }
    let off = hms(&z[1..])? * if z.starts_with('-') { -1 } else { 1 };
    Some(day * 86_400_000_000 + hms(b.get(11..)?)? - off)
}
fn z(us: i64) -> String { format!("{}Z", &iso_utc(us)[..19]) }

struct Post { t: i64, uri: String, text: String, p: J }
fn did(p: &J) -> J { p.get("author").and_then(|a| a.get("did")).cloned().unwrap_or(J::Null) }

/// → (코인별 프롬프트 자료 | 두 검색어 다 실패 = null, 원천별 오류, 기록용 meta(검색어별 수치·원 글)).
pub fn bluesky(asof: i64, get: Fetch, sleep: &dyn Fn(f64), now: i64) -> (J, J, J) {
    let since = asof - WINDOW;
    let (mut out, mut errs, mut queries, mut raw) = (obj! {}, obj! {}, obj! {}, obj! {});
    let (mut bad, mut dup, mut cap, mut late, mut delivered) = (0i64, 0i64, 0i64, 0i64, true);
    for (coin, qs) in QUERIES {
        let (mut kept, mut oks, mut oldest): (Vec<Post>, Vec<bool>, Vec<i64>) = (vec![], vec![], vec![]);
        for q in qs {
            let esc = |s: &str| s.replace('$', "%24").replace(':', "%3A");
            let url = format!("https://api.bsky.app/xrpc/app.bsky.feed.searchPosts?q={}&limit={PAGE}&sort=latest&lang=en&since={}&until={}", esc(q), esc(&z(since)), esc(&z(asof)));
            let one = || -> Res<Vec<J>> { let j = js::parse(&text(get(&url)?)?)?; j.get("posts").map(|p| p.arr().to_vec()).ok_or_else(|| "답에 posts 없음".into()) };      // 글이 0개인 답에도 posts 는 있다
            let (rows, retried) = match one() { Ok(r) => (Ok(r), false), Err(_) => { sleep(1.5); (one(), true) } };      // 두 번째의 오류를 errors 에 적는다
            let rows = match rows {
                Ok(r) => r,
                Err(e) => {
                    errs.set(&format!("bluesky:{}", q.trim_start_matches('$')), cut(&e, 200));
                    queries.set(q, obj! {"ok" => false, "retried" => true, "raw_n" => 0i64, "saturated" => false, "kept_n" => 0i64});
                    delivered = false;
                    oks.push(false);
                    continue;
                }
            };
            oks.push(true);
            let n = rows.len();
            let parsed: Vec<Post> = rows.into_iter().filter_map(|p| {
                let r = p.get("record")?;
                let (t, uri, text) = (when(r.get("createdAt")?.s()?)?, p.get("uri")?.s()?.to_string(), r.get("text").and_then(J::s).unwrap_or("").to_string());
                Some(Post { t, uri, text, p })
            }).collect();
            bad += (n - parsed.len()) as i64;
            raw.set(q, parsed.iter().map(|x| { let g = |k: &str| x.p.get(k).cloned().unwrap_or(J::Null); obj! {"uri" => x.uri.as_str(), "did" => did(&x.p), "created" => iso_utc(x.t), "indexed" => g("indexedAt"), "text" => cut(&x.text, 500), "likes" => g("likeCount"), "reposts" => g("repostCount"), "replies" => g("replyCount"), "is_reply" => x.p.get("record").is_some_and(|r| r.get("reply").is_some())} }).collect::<Vec<J>>());
            if n >= PAGE { oldest.extend(parsed.iter().map(|x| x.t).min()) }
            let n0 = kept.len();
            for x in parsed {
                if !(since..=asof).contains(&x.t) || !mentions(coin, &x.text) { continue }
                if x.p.get("indexedAt").and_then(J::s).and_then(when).is_some_and(|t| t > asof) { late += 1; continue }      // 판단 시각 뒤에 색인된 글은 그때 볼 수 없었다
                match kept.iter_mut().find(|k| k.uri == x.uri) { Some(k) => *k = x, None => kept.push(x) }
            }
            queries.set(q, obj! {"ok" => true, "retried" => retried, "raw_n" => n as i64, "saturated" => n >= PAGE, "kept_n" => (kept.len() - n0) as i64});
        }
        if !oks.contains(&true) { out.set(coin, J::Null); continue }
        let eff = oldest.iter().max().copied().unwrap_or(since);
        kept.retain(|x| x.t >= eff);
        kept.sort_by_key(|x| std::cmp::Reverse(x.t));
        let (mut last, mut texts, mut per) = (vec![], HashSet::new(), HashMap::<String, usize>::new());
        for x in kept {
            if !texts.insert(norm(&x.text)) { dup += 1; continue }
            let who = did(&x.p).s().filter(|s| !s.is_empty()).unwrap_or(&x.uri).to_string();
            let k = per.entry(who).or_default();
            if *k >= 2 { cap += 1; continue }
            *k += 1;
            let g = |k: &str| x.p.get(k).and_then(J::i).unwrap_or(0);
            let (likes, reposts) = (g("likeCount"), g("repostCount"));
            last.push((likes + reposts, x.t, obj! {"uri" => x.uri.as_str(), "created" => iso_utc(x.t), "text" => cut(&x.text, 200), "likes" => likes, "reposts" => reposts, "replies" => g("replyCount")}));
        }
        let n = last.len();
        let mut order: Vec<usize> = (0..n).filter(|i| last[*i].0 >= 1).collect();
        order.sort_by_key(|i| std::cmp::Reverse((last[*i].0, last[*i].1)));
        order.truncate(10);
        let top: Vec<J> = order.iter().map(|i| last[*i].2.clone()).collect();
        let latest: Vec<J> = (0..n).filter(|i| !order.contains(i)).take(10).map(|i| last[i].2.clone()).collect();
        out.set(coin, obj! {"posts_in_page" => n as i64, "page_covers_h" => round((asof - eff) as f64 / 1e6 / 3600.0, 2), "saturated" => !oldest.is_empty(), "partial_query" => oks.contains(&false), "top_engaged" => top, "latest" => latest});
    }
    let meta = obj! {"collected_at" => iso_utc(now), "rules" => rules(), "queries" => queries, "raw" => raw, "skipped_bad_post" => bad, "dropped_dup" => dup, "dropped_author_cap" => cap, "dropped_indexed_after" => late, "delivered" => delivered};
    (out, errs, meta)
}

/// 코인 자료에 SNS 를 더한다. 원 글(작성자 포함)은 dir/<시각>.json.gz 로 이 컴퓨터에만.
pub fn attach(snap: J, asof: i64, get: Fetch, sleep: &dyn Fn(f64), now: i64, dir: &Path) -> Res<J> {
    let (b, errs, mut meta) = bluesky(asof, get, sleep, now);
    if let Some(raw) = meta.pop("raw").filter(J::truthy) {
        let s = iso_utc(asof)[..19].replace(['-', ':'], "");
        let (name, e) = (format!("{s}Z.json.gz"), |x: std::io::Error| format!("원 글 저장: {x}"));
        std::fs::create_dir_all(dir).map_err(e)?;
        let plain = dir.join(format!("{s}.tmp"));
        std::fs::write(&plain, obj! {"asof" => iso_utc(asof), "raw" => raw}.dumps()).map_err(e)?;
        let z = std::process::Command::new("gzip").args(["-n", "-c", "-9"]).stdin(std::fs::File::open(&plain).map_err(e)?).output().map_err(e);
        std::fs::remove_file(&plain).ok();      // 임시 파일 — 남아도 기록과 무관
        let z = z?;
        if !z.status.success() { return Err(format!("gzip: {}", String::from_utf8_lossy(&z.stderr))) }
        std::fs::write(dir.join(&name), &z.stdout).map_err(e)?;
        meta = meta.with("raw_file", name).with("raw_sha256", sha256(&z.stdout));
    }
    let errors = snap.get("errors").cloned().unwrap_or(obj! {}).merge(errs);
    Ok(snap.with("bluesky", b).with("bluesky_meta", meta).with("errors", errors))
}
