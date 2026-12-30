//! config.yaml 읽기 — 설정이 실제로 쓰는 문법만: 표·목록·한 줄 표와 목록(여러 줄에 걸쳐도 됨)·앵커/별칭·따옴표·주석. `${ENV}` 는 글자 그대로 둔다.
//! 값은 PyYAML(safe_load)과 같다. 모르는 문법·겹친 키·탭·PyYAML 이 글자 아닌 것으로 읽는 맨글자(yes·012·12:30·날짜)는 줄 번호와 함께 오류 — 조용히 다른 값으로 매매하지 않는다.
use serde_json::{Map, Value};
use std::collections::HashMap;

pub type Res<T> = Result<T, String>;

struct Line { no: usize, indent: usize, text: String }
struct P { lines: Vec<Line>, i: usize, anchors: HashMap<String, Value> }

pub fn parse(text: &str) -> Res<Value> {
    let mut lines = vec![];
    for (n, l) in text.lines().enumerate() {
        if l.contains('\t') { return Err(format!("line {}: tabs are not used", n + 1)) }
        let t = l.trim();
        if !t.is_empty() && !t.starts_with('#') { lines.push(Line { no: n + 1, indent: l.len() - l.trim_start().len(), text: t.into() }) }
    }
    let mut p = P { lines, i: 0, anchors: HashMap::new() };
    if p.lines.is_empty() { return Err("it is empty".into()) }
    let v = p.block()?;
    if p.i < p.lines.len() { return Err(p.err("the indentation does not fit")) }
    Ok(v)
}
pub fn read(path: &std::path::Path) -> Res<Value> {
    parse(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?).map_err(|e| format!("{} {e}", path.display()))
}
/// The operating config: `config.yaml` with `config/private.yaml` next to it laid in (M107.2 — the private strategies' sections, coin lists and weights).
/// Every program reads the config through this. No private file = the public shape; one that cannot be read or parsed, or a key set in both files, is an error.
pub fn config(path: &std::path::Path) -> Res<Value> {
    let mut v = read(path)?;
    let p = path.parent().unwrap_or(std::path::Path::new("")).join("config/private.yaml");
    match std::fs::metadata(&p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(v),
        Err(e) => return Err(format!("{}: {e}", p.display())),
        Ok(_) => {}
    }
    merge(&mut v, read(&p)?, "").map_err(|e| format!("{}: {e}", p.display()))?;
    Ok(v)
}
/// Lays `add` into `base`: tables merge key by key; a key both files set (other than two tables) is an error — which one wins would be a guess.
pub fn merge(base: &mut Value, add: Value, at: &str) -> Res<()> {
    let (Value::Object(b), Value::Object(a)) = (base, add) else { return Err(format!("{}: not a table", if at.is_empty() { "(top level)" } else { at })) };
    for (k, v) in a {
        let here = format!("{at}.{k}");
        match b.get_mut(&k) {
            None => { b.insert(k, v); }
            Some(x) if x.is_object() && v.is_object() => merge(x, v, &here)?,
            Some(_) => return Err(format!("{here}: in both config files")),
        }
    }
    Ok(())
}

/// 줄 끝에 값 말고 남은 것이 없나(주석은 됨).
fn done(rest: &str) -> bool { let t = rest.trim_start(); t.is_empty() || (t.starts_with('#') && t.len() < rest.len()) }

impl P {
    fn err(&self, why: &str) -> String {
        let l = self.lines.get(self.i).or(self.lines.last());
        l.map_or(why.into(), |l| format!("line {}: {why} — {}", l.no, l.text))
    }
    fn item(&self, indent: usize) -> bool { self.lines.get(self.i).is_some_and(|l| l.indent == indent && (l.text == "-" || l.text.starts_with("- "))) }

    /// 지금 줄에서 시작하는 덩어리(표 또는 목록) — 같은 들여쓰기가 이어지는 동안.
    fn block(&mut self) -> Res<Value> {
        let indent = self.lines[self.i].indent;
        if self.item(indent) {
            let mut out = vec![];
            while self.item(indent) {
                let l = &mut self.lines[self.i];
                let rest = l.text[1..].trim_start().to_string();
                if done(&format!(" {rest}")) { return Err(self.err("unknown syntax (empty list item)")) }
                l.indent += l.text.len() - rest.len();               // `- 이름: 값` = 그 자리에서 시작하는 표
                l.text = rest;
                out.push(if self.key()?.is_some() { self.block()? } else { let t = self.lines[self.i].text.clone(); self.inline(&t)? });
            }
            return self.end(indent, Value::Array(out));
        }
        let mut out = Map::new();
        while self.lines.get(self.i).is_some_and(|l| l.indent == indent) && !self.item(indent) {
            let (k, rest) = self.key()?.ok_or_else(|| self.err("unknown syntax (not `name: value`)"))?;
            if out.contains_key(&k) { return Err(self.err("duplicate key")) }
            let v = self.value(&rest, indent)?;
            out.insert(k, v);
        }
        self.end(indent, Value::Object(out))
    }
    /// 덩어리 뒤에는 더 깊은 줄이 올 수 없다(이어진 여러 줄 글자·어긋난 들여쓰기).
    fn end(&self, indent: usize, v: Value) -> Res<Value> {
        if self.lines.get(self.i).is_some_and(|l| l.indent > indent) { return Err(self.err("the indentation does not fit")) }
        Ok(v)
    }

    /// 지금 줄이 `이름: …` 이면 (이름, 나머지).
    fn key(&self) -> Res<Option<(String, String)>> {
        let t = &self.lines[self.i].text;
        if t.starts_with(['[', '{']) { return Ok(None) }
        let at = if t.starts_with(['"', '\'']) {
            let n = self.quoted(t)?.1;
            if t[n..].starts_with(':') { n } else { return Ok(None) }
        } else {
            let body = &t[..t.find(" #").unwrap_or(t.len())];
            match body.find(": ").or(body.ends_with(':').then(|| body.len() - 1)) { Some(n) => n, None => return Ok(None) }
        };
        let rest = &t[at + 1..];
        if !rest.is_empty() && !rest.starts_with(' ') { return Err(self.err("unknown syntax (no space after `:`)")) }
        Ok(Some((self.name(t[..at].trim_end())?, rest.trim_start().to_string())))
    }
    fn name(&self, t: &str) -> Res<String> {
        match if t.starts_with(['"', '\'']) { Value::String(self.quoted(t)?.0) } else { self.plain(t)? } { Value::String(s) => Ok(s), _ => Err(self.err("a name must be text")) }
    }

    /// `이름:` 뒤의 값. 비었으면 다음 줄부터의 덩어리(목록은 이름과 같은 들여쓰기도 된다).
    fn value(&mut self, rest: &str, indent: usize) -> Res<Value> {
        if let Some(a) = rest.strip_prefix('&') {
            let (name, rest) = a.split_once(' ').unwrap_or((a, ""));
            if name.is_empty() || self.anchors.contains_key(name) { return Err(self.err("an anchor name is empty or a duplicate")) }
            let v = self.value(rest.trim_start(), indent)?;
            self.anchors.insert(name.into(), v.clone());
            return Ok(v);
        }
        if !done(&format!(" {rest}")) { return self.inline(rest) }
        let at = self.i;
        self.i += 1;
        match self.lines.get(self.i) {
            Some(l) if l.indent > indent => self.block(),
            _ if self.item(indent) => self.block(),
            _ => { self.i = at; Err(self.err("the value is empty")) }
        }
    }

    /// 한 줄 값: 따옴표 글자·별칭·한 줄 표와 목록·맨글자. 그 줄을 다 쓴다.
    fn inline(&mut self, t: &str) -> Res<Value> {
        let v = if t.starts_with(['[', '{']) {
            let (mut s, mut n) = (t.to_string(), 0);
            let v = self.flow(&mut s, &mut n)?;
            if !done(&s[n..]) { return Err(self.err("something follows the value")) }
            v
        } else if t.starts_with(['"', '\'']) {
            let (v, n) = self.quoted(t)?;
            if !done(&t[n..]) { return Err(self.err("something follows the value")) }
            Value::String(v)
        } else {
            let body = t[..t.find(" #").unwrap_or(t.len())].trim_end();
            match body.strip_prefix('*') { Some(a) => self.anchors.get(a).cloned().ok_or_else(|| self.err("no such alias"))?, None => self.plain(body)? }
        };
        self.i += 1;
        Ok(v)
    }

    /// `[…]`·`{…}` 하나를 읽고 n 을 닫는 괄호 뒤로. 줄이 끝나면 다음 줄을 잇는다.
    fn flow(&mut self, s: &mut String, n: &mut usize) -> Res<Value> {
        let map = s[*n..].starts_with('{');
        let close = if map { '}' } else { ']' };
        let (mut list, mut table) = (vec![], Map::new());
        *n += 1;
        loop {
            if self.next(s, n)? == close { *n += 1; break }
            let name = if map {
                let t = &s[*n..];
                let at = if t.starts_with(['"', '\'']) { self.quoted(t)?.1 } else { t.find([':', ',', '}', '{', '[', ']']).unwrap_or(t.len()) };
                if !t[at..].starts_with(": ") && &t[at..] != ":" { return Err(self.err("a one-line table lacks a value")) }
                let k = self.name(t[..at].trim_end())?;
                if table.contains_key(&k) { return Err(self.err("duplicate key")) }
                *n += at + 1;
                self.next(s, n)?;
                k
            } else { String::new() };
            let v = match s[*n..].chars().next() {
                Some('[' | '{') => self.flow(s, n)?,
                Some('"' | '\'') => { let (v, k) = self.quoted(&s[*n..])?; *n += k; Value::String(v) }
                _ => {
                    let t = &s[*n..];
                    let body = &t[..t.find([',', ']', '}', '[', '{']).unwrap_or(t.len()).min(t.find(" #").unwrap_or(t.len()))];
                    let v = self.plain(body.trim_end())?;
                    *n += body.len();
                    v
                }
            };
            if map { table.insert(name, v); } else { list.push(v) }
            match self.next(s, n)? { ',' => *n += 1, c if c == close => {} _ => return Err(self.err("unknown syntax (one-line table or list)")) }
        }
        Ok(if map { Value::Object(table) } else { Value::Array(list) })
    }
    /// 빈칸·주석을 지나 다음 글자. 줄이 끝났으면 다음 줄을 이어 붙인다.
    fn next(&mut self, s: &mut String, n: &mut usize) -> Res<char> {
        loop {
            *n += s[*n..].len() - s[*n..].trim_start().len();
            match s[*n..].chars().next() {
                Some('#') if s[..*n].ends_with(' ') => s.truncate(*n),
                Some(c) => return Ok(c),
                None if self.i + 1 < self.lines.len() => { self.i += 1; s.push(' '); s.push_str(&self.lines[self.i].text); }
                None => return Err(self.err("a bracket is not closed")),
            }
        }
    }

    /// 따옴표 글자와 그 길이(닫는 따옴표까지).
    fn quoted(&self, t: &str) -> Res<(String, usize)> {
        let q = &t[..1];
        let (mut out, mut n) = (String::new(), 1);
        loop {
            let k = t[n..].find(q).ok_or_else(|| self.err("a quote is not closed"))?;
            out.push_str(&t[n..n + k]);
            n += k + 1;
            if q == "'" && t[n..].starts_with('\'') { out.push('\''); n += 1 } else { break }
        }
        if q == "\"" && out.contains('\\') { return Err(self.err("backslashes in double quotes are not read (use single quotes)")) }
        Ok((out, n))
    }

    /// 맨글자 → 참/거짓·정수·소수·글자.
    fn plain(&self, t: &str) -> Res<Value> {
        const NOT_TEXT: [&str; 18] = ["yes", "Yes", "YES", "no", "No", "NO", "on", "On", "ON", "off", "Off", "OFF", "True", "TRUE", "False", "FALSE", "~", "="];
        if t.is_empty() || t == "-" || t == "?" || t == "<<" || t.starts_with(['&', '*', '!', '|', '>', '%', '@', '`', ',', '[', ']', '{', '}', '#', '"', '\'']) || t.starts_with("- ") || t.starts_with("? ")
            || t.starts_with("---") || t.starts_with("...") || t.starts_with(": ") || t.contains(": ") || t.ends_with(':') { return Err(self.err("unknown syntax")) }
        let quote = || Err(self.err("could be text, a number, true/false or a date — put it in quotes, or write it as true/false, 1 or 1.5"));
        if t == "true" || t == "false" { return Ok(Value::Bool(t == "true")) }
        if NOT_TEXT.contains(&t) || t.eq_ignore_ascii_case("null") { return quote() }
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        let u = t.strip_prefix('-').unwrap_or(t);
        if digits(u) { return if u.len() > 1 && u.starts_with('0') { quote() } else { t.parse::<i64>().map(Value::from).or_else(|_| quote()) } }
        let (m, e) = u.split_once(['e', 'E']).map_or((u, None), |(m, e)| (m, Some(e)));
        if m.split_once('.').is_some_and(|(a, b)| digits(a) && digits(b)) && e.is_none_or(|e| e.strip_prefix(['+', '-']).is_some_and(digits)) { return match t.parse::<f64>() { Ok(x) if x.is_finite() => Ok(x.into()), _ => quote() } }      // 1.0e+309 = 무한대 → JSON 에서는 null 이 된다
        let numeric = t.trim_start_matches(['+', '-']).trim_start_matches('.').starts_with(|c: char| c.is_ascii_digit()) || t.parse::<f64>().is_ok() || matches!(t.trim_start_matches(['+', '-']).to_ascii_lowercase().as_str(), ".inf" | ".nan");
        let word = u.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'+') && t == u && !t.starts_with('+') && !["0x", "0b", "0o"].iter().any(|p| t.starts_with(p)) && t.parse::<f64>().is_err();      // 1d·24x7·1d+1h = PyYAML 도 글자
        if numeric && !word { return quote() }
        Ok(Value::String(t.into()))
    }
}
