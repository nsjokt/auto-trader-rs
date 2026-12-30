//! 숫자·글자 표기 — 결산 파일은 파이썬 시절 것에 이어 쌓인다. 같은 값은 같은 글자여야 날짜끼리 견줄 수 있다.
use crate::Res;
use serde_json::{Map, Value};

/// 십진수로 정확히 반올림(딱 가운데는 짝수 쪽).
pub fn round(v: f64, n: usize) -> f64 { format!("{v:.n$}").parse().unwrap_or(v) }      // 방금 적은 수라 늘 읽힌다(아래 글자 나누기들도)

/// 소수의 가장 짧은 표기: 1.0 · 5.83e-05 · 1e+16.
pub fn num(v: f64) -> String {
    let s = format!("{v:?}");
    let Some((m, e)) = s.split_once('e') else { return s };
    let e: i32 = e.parse().unwrap_or(0);
    format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
}

/// 천 단위 쉼표, 소수 n 자리(부호 없이).
pub fn comma(v: f64, n: usize) -> String {
    let s = format!("{:.n$}", v.abs());
    let (a, b) = s.split_once('.').map_or((s.as_str(), String::new()), |(a, b)| (a, format!(".{b}")));
    let g: Vec<&str> = a.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap_or("")).collect();
    g.join(",") + &b
}

/// 한 줄 JSON — 쉼표·쌍점 뒤에 한 칸.
pub fn json(v: &Value) -> String {
    match v {
        Value::Number(n) => if n.is_f64() { num(n.as_f64().unwrap_or(0.0)) } else { n.to_string() },
        Value::Array(a) => format!("[{}]", a.iter().map(json).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, x)| format!("{}: {}", Value::String(k.clone()), json(x))).collect::<Vec<_>>().join(", ")),
        _ => v.to_string(),
    }
}

/// 쉼표 표의 칸 하나.
pub fn cell(s: &str) -> String { if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.into() } }

/// 쉼표 표 → 줄마다 칸들.
pub fn csv(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (vec![], vec![], String::new(), false);
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if quoted && it.peek() == Some(&'"') => { it.next(); cell.push('"') }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\n' if !quoted => { row.push(std::mem::take(&mut cell)); rows.push(std::mem::take(&mut row)) }
            '\r' if !quoted => {}
            c => cell.push(c),
        }
    }
    if !row.is_empty() { row.push(cell); rows.push(row) }
    rows
}

pub fn html(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#x27;") }

/// 원장의 metadata: JSON 이거나 파이썬 표기({'a': None}). 못 읽으면 오류 — 청산 이유·펀딩이 조용히 비지 않게.
pub fn meta(s: &str) -> Res<Map<String, Value>> {
    if s.is_empty() { return Ok(Map::new()) }
    if let Ok(Value::Object(m)) = serde_json::from_str(s) { return Ok(m) }
    let mut p = Lit { s, i: 0 };
    match p.value() { Some(Value::Object(m)) if p.rest().is_empty() => Ok(m), _ => Err(format!("could not read the metadata of a trade: {}", s.chars().take(80).collect::<String>())) }
}

struct Lit<'a> { s: &'a str, i: usize }
impl Lit<'_> {
    fn rest(&mut self) -> &str { let t = self.s[self.i..].trim_start(); self.i = self.s.len() - t.len(); &self.s[self.i..] }
    fn eat(&mut self, c: char) -> bool { let ok = self.rest().starts_with(c); if ok { self.i += c.len_utf8() } ok }
    fn list<T>(&mut self, end: char, mut f: impl FnMut(&mut Self) -> Option<T>) -> Option<Vec<T>> {
        let mut out = vec![];
        while !self.eat(end) { out.push(f(self)?); if !self.eat(',') { return self.eat(end).then_some(out) } }
        Some(out)
    }
    fn value(&mut self) -> Option<Value> {
        if self.eat('{') { return self.list('}', |p| { let k = p.value()?.as_str()?.to_string(); if !p.eat(':') { return None } Some((k, p.value()?)) }).map(|v| Value::Object(v.into_iter().collect())) }
        if self.eat('[') { return self.list(']', Self::value).map(Value::Array) }
        if self.eat('(') { return self.list(')', Self::value).map(Value::Array) }
        for q in ['\'', '"'] { if self.eat(q) { return self.text(q).map(Value::String) } }
        for (w, v) in [("None", Value::Null), ("True", true.into()), ("False", false.into())] { if self.rest().starts_with(w) { self.i += w.len(); return Some(v) } }
        let n = self.rest().find(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c))).unwrap_or(self.s.len() - self.i);
        let t = &self.s[self.i..self.i + n];
        let v = t.parse::<i64>().map(Value::from).ok().or_else(|| t.parse::<f64>().ok().filter(|x| x.is_finite()).map(Value::from))?;
        self.i += n;
        Some(v)
    }
    fn text(&mut self, q: char) -> Option<String> {
        let (mut out, mut it) = (String::new(), self.s[self.i..].char_indices());
        while let Some((k, c)) = it.next() {
            match c {
                c if c == q => { self.i += k + 1; return Some(out) }
                '\\' => out.push(match it.next()?.1 { 'n' => '\n', 'r' => '\r', 't' => '\t', c @ ('\\' | '\'' | '"') => c, _ => return None }),
                c => out.push(c),
            }
        }
        None
    }
}
