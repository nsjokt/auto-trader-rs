//! Reading news feeds (RSS) — strict XML and mail dates. Gives the same answers as xml.etree and email.utils of the old ledger: broken XML fails the whole source, an unreadable date drops only that item.
use crate::Res;

/// Title and date text of one <item> (None when there is no such tag). Of the first such tag directly below, the text up to the next tag.
#[derive(Debug, Default, PartialEq)]
pub struct Item { pub title: Option<String>, pub date: Option<String> }

struct Open { name: String, ns: String, text: String, plain: bool, item: Option<usize>, kid: bool }      // ns = the default namespace in force here, plain = a name without a namespace, item = the item this tag opens

pub fn items(bytes: &[u8]) -> Res<Vec<Item>> {
    let s = decode(bytes)?;
    let s = s.strip_prefix('\u{feff}').unwrap_or(&s).replace("\r\n", "\n").replace('\r', "\n");
    if let Some(c) = s.chars().find(|c| (*c as u32) < 0x20 && !"\n\t".contains(*c) || matches!(*c, '\u{fffe}' | '\u{ffff}')) { return Err(format!("XML 글자 U+{:04X}", c as u32)) }
    let (mut out, mut open, mut i, mut root) = (Vec::<Item>::new(), Vec::<Open>::new(), 0, false);
    let bad = |i: usize, w: &str| format!("XML {w}(자리 {i})");
    let until = |i: usize, end: &str| s[i..].find(end).map(|k| i + k).ok_or_else(|| bad(i, "안 닫힘"));
    while i < s.len() {
        let rest = &s[i..];
        if !rest.starts_with('<') {
            let end = rest.find('<').map_or(s.len(), |k| i + k);
            let raw = &s[i..end];
            match open.last_mut() {
                Some(o) => { if raw.contains("]]>") { return Err(bad(i, "글 안의 ]]>")) } let t = unescape(raw)?; if !o.kid { o.text += &t } }
                None => if !raw.trim_matches([' ', '\t', '\n']).is_empty() { return Err(bad(i, "바깥 글")) },
            }
            i = end;
        } else if rest.starts_with("<!--") {
            let end = until(i + 4, "--")?;
            if !s[end..].starts_with("-->") { return Err(bad(end, "주석 안의 --")) }
            i = end + 3;
        } else if rest.starts_with("<![CDATA[") {
            let end = until(i + 9, "]]>")?;
            let o = open.last_mut().ok_or_else(|| bad(i, "바깥 CDATA"))?;
            if !o.kid { o.text += &s[i + 9..end] }
            i = end + 3;
        } else if rest.starts_with("<?") {
            if i > 0 && rest[2..].to_ascii_lowercase().starts_with("xml") && rest[5..].starts_with([' ', '\n', '\t', '?']) { return Err(bad(i, "선언이 처음이 아님")) }
            i = until(i + 2, "?>")? + 2;
        } else if rest.starts_with("<!DOCTYPE") {
            let end = until(i, ">")?;
            if root || s[i..end].contains('[') { return Err(bad(i, "DOCTYPE")) }      // shortcut: a DOCTYPE with definitions inside the document is not read — none of the present feeds has one
            i = end + 1;
        } else if let Some(r) = rest.strip_prefix("</") {
            let end = until(i, ">")?;
            let name = r[..end - i - 2].trim_end_matches([' ', '\t', '\n']);
            let o = open.pop().filter(|o| o.name == name).ok_or_else(|| bad(i, "짝이 다른 닫는 태그"))?;
            close(o, &mut open, &mut out);
            i = end + 1;
        } else {
            if open.is_empty() && root { return Err(bad(i, "뿌리가 둘")) }
            root = true;
            let (name, attrs, empty, end) = tag(&s, i)?;
            let ns = attrs.iter().find(|a| a.0 == "xmlns").map(|a| a.1.clone()).or_else(|| open.last().map(|o| o.ns.clone())).unwrap_or_default();
            let plain = ns.is_empty() && !name.contains(':');
            let item = (plain && name == "item").then(|| { out.push(Item::default()); out.len() - 1 });      // order written = order opened
            if let Some(p) = open.last_mut() { p.kid = true }
            let o = Open { name, ns, text: String::new(), plain, item, kid: false };
            if empty { close(o, &mut open, &mut out) } else { open.push(o) }
            i = end;
        }
    }
    if !root || !open.is_empty() { return Err(bad(i, "끝나지 않음")) }
    Ok(out)
}
fn close(o: Open, open: &mut [Open], out: &mut [Item]) {
    let Some(k) = open.last().and_then(|p| p.item).filter(|_| o.plain) else { return };
    let slot = match o.name.as_str() { "title" => &mut out[k].title, "pubDate" => &mut out[k].date, _ => return };
    if slot.is_none() { *slot = Some(o.text) }
}
fn name_ok(n: &str) -> bool { n.chars().enumerate().all(|(i, c)| c.is_alphabetic() || c == '_' || c == ':' || c as u32 > 0x7f || i > 0 && (c.is_ascii_digit() || c == '-' || c == '.')) && !n.is_empty() }
/// An opening tag: (name, attributes, empty tag, next position).
fn tag(s: &str, at: usize) -> Res<(String, Vec<(String, String)>, bool, usize)> {
    let bad = |w: &str| Err(format!("XML 태그 {w}(자리 {at})"));
    let ws = [' ', '\t', '\n'];
    let mut r = &s[at + 1..];
    let cut = r.find([' ', '\t', '\n', '>', '/']).unwrap_or(r.len());
    let name = r[..cut].to_string();
    if !name_ok(&name) { return bad("이름") }
    r = &r[cut..];
    let mut attrs: Vec<(String, String)> = vec![];
    loop {
        let t = r.trim_start_matches(ws);
        if let Some(x) = t.strip_prefix("/>") { return Ok((name, attrs, true, s.len() - x.len())) }
        if let Some(x) = t.strip_prefix('>') { return Ok((name, attrs, false, s.len() - x.len())) }
        if t.len() == r.len() { return bad("모양") }
        let Some((k, v)) = t.split_once('=') else { return bad("속성") };
        let (k, v) = (k.trim_end_matches(ws), v.trim_start_matches(ws));
        let Some(q) = v.chars().next().filter(|q| "\"'".contains(*q)) else { return bad("따옴표") };
        let Some((val, x)) = v[1..].split_once(q) else { return bad("따옴표") };
        if !name_ok(k) || val.contains('<') || attrs.iter().any(|a| a.0 == k) { return bad("속성") }
        attrs.push((k.into(), unescape(val)?));
        r = x;
    }
}
fn unescape(s: &str) -> Res<String> {
    let mut parts = s.split('&');
    let mut o = parts.next().unwrap_or("").to_string();
    for p in parts {
        let bad = || format!("XML & 표기 {}", p.chars().take(20).collect::<String>());
        let (e, rest) = p.split_once(';').ok_or_else(bad)?;
        o.push(match e {
            "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'',
            _ => {
                let n = match e.strip_prefix("#x") { Some(h) => u32::from_str_radix(h, 16).ok(), None => e.strip_prefix('#').and_then(|d| d.parse().ok()) };
                n.and_then(char::from_u32).filter(|c| *c as u32 >= 0x20 || "\t\n\r".contains(*c)).ok_or_else(bad)?
            }
        });
        o += rest;
    }
    Ok(o)
}
fn decode(b: &[u8]) -> Res<String> {
    let head = String::from_utf8_lossy(&b[..b.len().min(200)]).to_ascii_lowercase();
    let enc = head.strip_prefix("<?xml").and_then(|h| h.split("?>").next()).and_then(|h| h.split_once("encoding")).and_then(|(_, r)| r.split(['"', '\'']).nth(1).map(String::from)).unwrap_or_else(|| "utf-8".into());
    match enc.as_str() {
        "utf-8" | "us-ascii" => String::from_utf8(b.to_vec()).map_err(|e| format!("XML 글자 깨짐: {e}")),
        "iso-8859-1" => Ok(b.iter().map(|x| *x as char).collect()),
        x => Err(format!("모르는 글자 묶음 {x}")),
    }
}

const MONTHS: [&str; 24] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec", "january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
/// Mail date (RFC 2822 and its common variants) → UTC seconds. Without a zone it is read as UTC. Same rules as email.utils.parsedate_to_datetime.
pub fn mail_date(s: &str) -> Option<i64> {
    let mut d: Vec<&str> = s.split(|c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)).filter(|x| !x.is_empty()).collect();
    let first = *d.first()?;
    if first.ends_with(',') || ["mon", "tue", "wed", "thu", "fri", "sat", "sun"].contains(&first.to_lowercase().as_str()) { d.remove(0); } else if let Some(i) = first.rfind(',') { d[0] = &first[i + 1..] }
    if d.len() == 3 { let p: Vec<&str> = d[0].split('-').collect(); if p.len() == 3 { d.splice(0..1, p); } }
    if d.len() == 4 {
        let t = d[3];
        match t.find('+').or_else(|| t.find('-')) { Some(i) if i > 0 => { d[3] = &t[..i]; d.push(&t[i..]) } _ => d.push("") }
    }
    let [mut dd, mm, mut yy, mut tm, mut tz] = *d.get(..5)? else { return None };
    if dd.is_empty() || mm.is_empty() || yy.is_empty() { return None }
    let month = |m: &str| MONTHS.iter().position(|x| *x == m.to_lowercase());
    let m = match month(mm) { Some(m) => m, None => { let m = month(dd)?; dd = mm; m } } % 12 + 1;
    dd = dd.strip_suffix(',').unwrap_or(dd);
    if yy.find(':').is_some_and(|i| i > 0) { (yy, tm) = (tm, yy) }
    yy = yy.strip_suffix(',').unwrap_or(yy);
    if !yy.chars().next()?.is_ascii_digit() { (yy, tz) = (tz, yy) }
    tm = tm.strip_suffix(',').unwrap_or(tm);
    let parts: Vec<&str> = if tm.contains(':') { tm.split(':').collect() } else if tm.contains('.') { tm.split('.').collect() } else { return None };
    let int = |x: &str| x.parse::<i64>().ok();      // not a number = not a date — the caller sees None
    let (h, mi, se) = match parts[..] { [h, m] => (int(h)?, int(m)?, 0), [h, m, s] => (int(h)?, int(m)?, int(s)?), _ => return None };
    let (mut y, day) = (int(yy)?, int(dd)?);
    if y < 100 { y += if y > 68 { 1900 } else { 2000 } }
    let z = tz.to_uppercase();
    let off = match z.as_str() { "UT" | "UTC" | "GMT" | "Z" => 0, "AST" | "EDT" => -400, "ADT" => -300, "EST" | "CDT" => -500, "CST" | "MDT" => -600, "MST" | "PDT" => -700, "PST" => -800, x => int(x).unwrap_or(0) };
    let off = off.signum() * (off.abs() / 100 * 3600 + off.abs() % 100 * 60);
    if !(1..=9999).contains(&y) || !(0..24).contains(&h) || !(0..60).contains(&mi) || !(0..60).contains(&se) || off.abs() >= 86_400 { return None }
    let t = at_data::calendar::day(y, m as i64, day);
    if day < 1 || at_data::calendar::iso(t) != format!("{y:04}-{m:02}-{day:02}") { return None }
    Some(t * 86_400 + h * 3600 + mi * 60 + se - off)
}
