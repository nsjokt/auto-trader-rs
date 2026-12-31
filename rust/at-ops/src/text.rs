//! How numbers and text are written — settlement files continue those from the Python days. The same value must be the same text, or dates cannot be compared.
use crate::Res;
use serde_json::{Map, Value};

/// Rounds exactly in decimal (a tie goes to the even side).
pub fn round(v: f64, n: usize) -> f64 { format!("{v:.n$}").parse().unwrap_or(v) }      // a number written just now can always be read (the same for the splits of text below)

/// Shortest form of a decimal: 1.0 · 5.83e-05 · 1e+16.
pub fn num(v: f64) -> String {
    let s = format!("{v:?}");
    let Some((m, e)) = s.split_once('e') else { return s };
    let e: i32 = e.parse().unwrap_or(0);
    format!("{m}e{}{:02}", if e < 0 { '-' } else { '+' }, e.abs())
}

/// Thousands commas, n decimals (no sign).
pub fn comma(v: f64, n: usize) -> String {
    let s = format!("{:.n$}", v.abs());
    let (a, b) = s.split_once('.').map_or((s.as_str(), String::new()), |(a, b)| (a, format!(".{b}")));
    let g: Vec<&str> = a.as_bytes().rchunks(3).rev().map(|c| std::str::from_utf8(c).unwrap_or("")).collect();
    g.join(",") + &b
}

/// One-line JSON — a space after commas and colons.
pub fn json(v: &Value) -> String {
    match v {
        Value::Number(n) => if n.is_f64() { num(n.as_f64().unwrap_or(0.0)) } else { n.to_string() },
        Value::Array(a) => format!("[{}]", a.iter().map(json).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!("{{{}}}", o.iter().map(|(k, x)| format!("{}: {}", Value::String(k.clone()), json(x))).collect::<Vec<_>>().join(", ")),
        _ => v.to_string(),
    }
}

/// One cell of a comma-separated table.
pub fn cell(s: &str) -> String { if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.into() } }

/// Comma-separated table → cells per row.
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

/// metadata of the ledger: JSON or Python notation ({'a': None}). An error when it cannot be read — so that exit reason and funding do not go empty in silence.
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
