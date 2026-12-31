//! JSON that gives the same characters as Python's json — key order (as written), integers apart from decimals, notation of decimals, separators. Needed because the ledger's hashes and prompts work character by character.
use crate::Res;

#[derive(Clone, Debug, PartialEq)]
pub enum J { Null, Bool(bool), Int(i128), Float(f64), Str(String), Arr(Vec<J>), Obj(Vec<(String, J)>) }
use J::*;

impl From<&str> for J { fn from(x: &str) -> J { Str(x.into()) } }
impl From<String> for J { fn from(x: String) -> J { Str(x) } }
impl From<i64> for J { fn from(x: i64) -> J { Int(x as i128) } }
impl From<f64> for J { fn from(x: f64) -> J { Float(x) } }
impl From<bool> for J { fn from(x: bool) -> J { Bool(x) } }
impl<T: Into<J>> From<Option<T>> for J { fn from(x: Option<T>) -> J { x.map_or(Null, Into::into) } }
impl<T: Into<J>> From<Vec<T>> for J { fn from(x: Vec<T>) -> J { Arr(x.into_iter().map(Into::into).collect()) } }

/// An object in the order written.
#[macro_export]
macro_rules! obj { ($($k:expr => $v:expr),* $(,)?) => { $crate::ledger::js::J::Obj(vec![$(($k.to_string(), $crate::ledger::js::J::from($v))),*]) } }

impl J {
    pub fn get(&self, k: &str) -> Option<&J> { if let Obj(v) = self { v.iter().find(|x| x.0 == k).map(|x| &x.1) } else { None } }
    /// None when absent or null.
    pub fn some(&self, k: &str) -> Option<&J> { self.get(k).filter(|x| **x != Null) }
    /// A key that is there keeps its place, a new one goes to the end (a Python dict).
    pub fn set(&mut self, k: &str, x: impl Into<J>) { if let Obj(v) = self { let x = x.into(); match v.iter_mut().find(|e| e.0 == k) { Some(e) => e.1 = x, None => v.push((k.into(), x)) } } }
    pub fn pop(&mut self, k: &str) -> Option<J> { if let Obj(v) = self { v.iter().position(|e| e.0 == k).map(|i| v.remove(i).1) } else { None } }
    pub fn with(mut self, k: &str, x: impl Into<J>) -> J { self.set(k, x); self }
    /// {**self, **other}
    pub fn merge(mut self, o: J) -> J { if let Obj(v) = o { for (k, x) in v { self.set(&k, x) } } self }
    pub fn s(&self) -> Option<&str> { if let Str(x) = self { Some(x) } else { None } }
    pub fn i(&self) -> Option<i64> { if let Int(x) = self { i64::try_from(*x).ok() } else { None } }
    pub fn n(&self) -> Option<f64> { match self { Int(x) => Some(*x as f64), Float(x) => Some(*x), _ => None } }
    /// float(x): exchanges give numbers as text.
    pub fn float(&self) -> Res<f64> { self.n().or_else(|| self.s()?.trim().parse().ok()).ok_or_else(|| format!("수가 아님: {}", self.dumps())) }
    pub fn arr(&self) -> &[J] { if let Arr(v) = self { v } else { &[] } }
    pub fn obj(&self) -> &[(String, J)] { if let Obj(v) = self { v } else { &[] } }
    pub fn str(&self, k: &str) -> Res<&str> { self.get(k).and_then(J::s).ok_or_else(|| format!("{k} 없음")) }
    pub fn int(&self, k: &str) -> Res<i64> { self.get(k).and_then(J::i).ok_or_else(|| format!("{k} 없음")) }
    pub fn num(&self, k: &str) -> Res<f64> { self.get(k).and_then(J::n).ok_or_else(|| format!("{k} 없음")) }
    /// True or false as Python sees it.
    pub fn truthy(&self) -> bool { match self { Null => false, Bool(b) => *b, Int(i) => *i != 0, Float(f) => *f != 0.0, Str(s) => !s.is_empty(), Arr(a) => !a.is_empty(), Obj(o) => !o.is_empty() } }

    /// json.dumps(x, ensure_ascii=False)
    pub fn dumps(&self) -> String { self.write(Style { item: ", ", key: ": ", ..PLAIN }) }
    /// json.dumps(x, ensure_ascii=False, separators=(",", ":"))
    pub fn compact(&self) -> String { self.write(PLAIN) }
    /// json.dumps(x, sort_keys=True, ensure_ascii=False)
    pub fn sorted(&self) -> String { self.write(Style { item: ", ", key: ": ", sort: true, ..PLAIN }) }
    /// json.dumps(x)
    pub fn ascii(&self) -> String { self.write(Style { item: ", ", key: ": ", ascii: true, ..PLAIN }) }
    /// json.dumps(x, ensure_ascii=False, indent=1)
    pub fn indented(&self) -> String { self.write(Style { key: ": ", indent: true, ..PLAIN }) }
    fn write(&self, st: Style) -> String { let mut o = String::new(); put(self, st, 0, &mut o); o }
}

#[derive(Clone, Copy)]
struct Style { item: &'static str, key: &'static str, sort: bool, ascii: bool, indent: bool }
const PLAIN: Style = Style { item: ",", key: ":", sort: false, ascii: false, indent: false };

fn put(x: &J, st: Style, depth: usize, o: &mut String) {
    let line = |o: &mut String, d: usize| if st.indent { o.push('\n'); (0..d).for_each(|_| o.push(' ')) };
    match x {
        Null => o.push_str("null"),
        Bool(b) => o.push_str(if *b { "true" } else { "false" }),
        Int(i) => o.push_str(&i.to_string()),
        Float(f) => o.push_str(&repr(*f)),
        Str(s) => quote(s, st.ascii, o),
        Arr(v) if v.is_empty() => o.push_str("[]"),
        Obj(v) if v.is_empty() => o.push_str("{}"),
        Arr(v) => {
            o.push('[');
            for (i, x) in v.iter().enumerate() { if i > 0 { o.push_str(st.item) } line(o, depth + 1); put(x, st, depth + 1, o) }
            line(o, depth);
            o.push(']');
        }
        Obj(v) => {
            let mut v: Vec<&(String, J)> = v.iter().collect();
            if st.sort { v.sort_by(|a, b| a.0.cmp(&b.0)) }
            o.push('{');
            for (i, (k, x)) in v.into_iter().enumerate() { if i > 0 { o.push_str(st.item) } line(o, depth + 1); quote(k, st.ascii, o); o.push_str(st.key); put(x, st, depth + 1, o) }
            line(o, depth);
            o.push('}');
        }
    }
}
fn quote(s: &str, ascii: bool, o: &mut String) {
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"), '\u{8}' => o.push_str("\\b"), '\u{c}' => o.push_str("\\f"),
            c if (c as u32) < 0x20 || ascii && !(' '..='~').contains(&c) => for u in c.encode_utf16(&mut [0; 2]) { o.push_str(&format!("\\u{u:04x}")) },
            c => o.push(c),
        }
    }
    o.push('"');
}

/// Python's repr(float): the shortest number that reads back the same. When two of that length are equally near, the one with an even last digit (Rust takes the larger — common with Yahoo's float32 values). Exponents below −4 or from 16 on give exponent notation (two digits or more).
pub fn repr(x: f64) -> String {
    if x.is_nan() { return "NaN".into() }
    if x.is_infinite() { return if x > 0.0 { "Infinity" } else { "-Infinity" }.into() }
    let short = format!("{x:e}");
    let e = format!("{x:.*e}", short.split_once('e').unwrap().0.trim_start_matches('-').len().saturating_sub(2));
    let e = if e.parse() == Ok(x) { e } else { short };
    let (m, p) = e.split_once('e').unwrap();
    let p: i32 = p.parse().unwrap();
    if x != 0.0 && !(-4..16).contains(&p) { return format!("{m}e{}{:02}", if p < 0 { '-' } else { '+' }, p.abs()) }
    let (sign, d) = m.strip_prefix('-').map_or(("", m), |d| ("-", d));
    let mut d = d.replace('.', "");
    if p < 0 { return format!("{sign}0.{}{d}", "0".repeat(-p as usize - 1)) }
    let whole = p as usize + 1;
    while d.len() <= whole { d.push('0') }
    format!("{sign}{}.{}", &d[..whole], &d[whole..])
}
/// Python's round(x, n): rounds the exact value, a precise half goes to even.
pub fn round(x: f64, n: usize) -> f64 { format!("{x:.n$}").parse().unwrap() }

/// The whole text is one JSON.
pub fn parse(s: &str) -> Res<J> {
    let (x, i) = prefix(s)?;
    if s.as_bytes()[i..].iter().all(|b| b" \t\n\r".contains(b)) { Ok(x) } else { Err(format!("JSON 뒤에 글이 더 있음(자리 {i})")) }
}
/// One JSON from the front and where it ended (raw_decode).
pub fn prefix(s: &str) -> Res<(J, usize)> {
    let mut p = P { s, b: s.as_bytes(), i: 0 };
    let x = p.value(0)?;
    Ok((x, p.i))
}
struct P<'a> { s: &'a str, b: &'a [u8], i: usize }
impl P<'_> {
    fn bad<T>(&self, what: &str) -> Res<T> { Err(format!("JSON {what}(자리 {})", self.i)) }
    fn ws(&mut self) { while self.b.get(self.i).is_some_and(|b| b" \t\n\r".contains(b)) { self.i += 1 } }
    fn eat(&mut self, t: &str) -> bool { let ok = self.b[self.i..].starts_with(t.as_bytes()); if ok { self.i += t.len() } ok }
    fn value(&mut self, depth: usize) -> Res<J> {
        if depth > 500 { return self.bad("너무 깊음") }
        self.ws();
        match self.b.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut o = Obj(vec![]);
                self.ws();
                if self.eat("}") { return Ok(o) }
                loop {
                    self.ws();
                    if self.b.get(self.i) != Some(&b'"') { return self.bad("열쇠 자리") }
                    let k = self.string()?;
                    self.ws();
                    if !self.eat(":") { return self.bad(": 자리") }
                    let x = self.value(depth + 1)?;
                    o.set(&k, x);
                    self.ws();
                    if self.eat("}") { return Ok(o) }
                    if !self.eat(",") { return self.bad(", 자리") }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut v = vec![];
                self.ws();
                if self.eat("]") { return Ok(Arr(v)) }
                loop {
                    v.push(self.value(depth + 1)?);
                    self.ws();
                    if self.eat("]") { return Ok(Arr(v)) }
                    if !self.eat(",") { return self.bad(", 자리") }
                }
            }
            Some(b'"') => self.string().map(Str),
            _ => {
                for (t, x) in [("null", Null), ("true", Bool(true)), ("false", Bool(false)), ("NaN", Float(f64::NAN)), ("Infinity", Float(f64::INFINITY)), ("-Infinity", Float(f64::NEG_INFINITY))] { if self.eat(t) { return Ok(x) } }
                self.number()
            }
        }
    }
    fn digits(&mut self) -> usize { let a = self.i; while self.b.get(self.i).is_some_and(u8::is_ascii_digit) { self.i += 1 } self.i - a }
    fn number(&mut self) -> Res<J> {
        let a = self.i;
        self.eat("-");
        if !self.eat("0") && self.digits() == 0 { self.i = a; return self.bad("값 자리") }
        let (mut end, mut real) = (self.i, false);
        if self.eat(".") && self.digits() > 0 { (end, real) = (self.i, true) }
        self.i = end;
        if (self.eat("e") || self.eat("E")) && { let _ = self.eat("+") || self.eat("-"); self.digits() > 0 } { (end, real) = (self.i, true) }      // the exponent's sign is optional
        self.i = end;
        let t = &self.s[a..end];
        if real { Ok(Float(t.parse().unwrap())) } else { t.parse().map(Int).or_else(|_| self.bad("너무 큰 정수")) }
    }
    fn hex(&mut self) -> Res<u16> {
        let h = self.s.get(self.i..self.i + 4).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        let Some(h) = h else { return self.bad("\\u 모양") };
        self.i += 4;
        Ok(u16::from_str_radix(h, 16).unwrap())
    }
    fn string(&mut self) -> Res<String> {
        self.i += 1;
        let mut o = String::new();
        loop {
            let a = self.i;
            while self.b.get(self.i).is_some_and(|b| *b >= 0x20 && *b != b'"' && *b != b'\\') { self.i += 1 }
            o.push_str(&self.s[a..self.i]);
            match self.b.get(self.i) {
                Some(b'"') => { self.i += 1; return Ok(o) }
                Some(b'\\') => {
                    let c = self.b.get(self.i + 1).copied();
                    self.i += 2;
                    match c {
                        Some(c @ (b'"' | b'\\' | b'/')) => o.push(c as char),
                        Some(b'n') => o.push('\n'), Some(b'r') => o.push('\r'), Some(b't') => o.push('\t'), Some(b'b') => o.push('\u{8}'), Some(b'f') => o.push('\u{c}'),
                        Some(b'u') => {
                            let hi = self.hex()?;
                            let at = self.i;
                            let pair = if (0xd800..0xdc00).contains(&hi) && self.eat("\\u") { let lo = self.hex()?; if (0xdc00..0xe000).contains(&lo) { vec![hi, lo] } else { self.i = at; vec![hi] } } else { vec![hi] };
                            // half of a surrogate pair is not a character — Python dies writing it to a file. Here it becomes �
                            o.extend(char::decode_utf16(pair).map(|r| r.unwrap_or('\u{fffd}')));
                        }
                        _ => return self.bad("\\ 뒤 글자"),
                    }
                }
                _ => return self.bad("글자열 안의 제어 글자 또는 끝"),
            }
        }
    }
}
