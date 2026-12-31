//! The metadata cell of a ledger record, read back.
use serde_json::{json, Map, Value};

/// metadata and engine_state of the ledger: JSON or Python notation ({'a': None}). A cell never written is empty; one that is written but cannot be read says so — it shows in the reason field of the trade.
pub fn meta(raw: &Value) -> Value {
    let s = raw.as_str().unwrap_or("");
    if s.trim().is_empty() { return json!({}) }
    let v = serde_json::from_str(s).ok().or_else(|| { let mut p = Lit { s: s.as_bytes(), i: 0 }; let v = p.value(0)?; p.gap(); (p.i == s.len()).then_some(v) });
    v.filter(Value::is_object).unwrap_or(json!({"reason": "could not read the record", "error": "could not read the record"}))
}

struct Lit<'a> { s: &'a [u8], i: usize }
impl Lit<'_> {
    fn gap(&mut self) { while self.s.get(self.i).is_some_and(u8::is_ascii_whitespace) { self.i += 1 } }
    fn eat(&mut self, c: u8) -> bool { self.gap(); let ok = self.s.get(self.i) == Some(&c); self.i += ok as usize; ok }
    fn value(&mut self, depth: usize) -> Option<Value> {
        if depth > 32 { return None }
        self.gap();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut m = Map::new();
                while !self.eat(b'}') {
                    let k = match self.value(depth + 1)? { Value::String(k) => k, Value::Number(n) => n.to_string(), _ => return None };
                    if !self.eat(b':') { return None }
                    m.insert(k, self.value(depth + 1)?);
                    if !self.eat(b',') { if self.eat(b'}') { break } return None }
                }
                Some(Value::Object(m))
            }
            c @ (b'[' | b'(') => {
                self.i += 1;
                let (end, mut a) = (if c == b'[' { b']' } else { b')' }, vec![]);
                while !self.eat(end) {
                    a.push(self.value(depth + 1)?);
                    if !self.eat(b',') { if self.eat(end) { break } return None }
                }
                Some(Value::Array(a))
            }
            q @ (b'\'' | b'"') => { self.i += 1; self.text(q) }
            _ => {
                let from = self.i;
                while self.s.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() || b"+-.".contains(c)) { self.i += 1 }
                match std::str::from_utf8(&self.s[from..self.i]).ok()? {
                    "None" => Some(Value::Null), "True" => Some(json!(true)), "False" => Some(json!(false)),
                    n if n.contains(|c: char| c.is_ascii_digit()) => n.parse::<i64>().map(|x| json!(x)).or(n.parse::<f64>().map(|x| json!(x))).ok(),
                    _ => None,      // datetime(...), nan and so on
                }
            }
        }
    }
    fn text(&mut self, q: u8) -> Option<Value> {
        let mut out = vec![];
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            if c == q { return String::from_utf8(out).ok().map(Value::String) }
            if c != b'\\' { out.push(c); continue }
            let e = *self.s.get(self.i)?;
            self.i += 1;
            let hex = match e { b'n' => { out.push(b'\n'); continue } b'r' => { out.push(b'\r'); continue } b't' => { out.push(b'\t'); continue } b'x' => 2, b'u' => 4, b'U' => 8, b'\\' | b'\'' | b'"' => { out.push(e); continue } _ => return None };
            let n = u32::from_str_radix(std::str::from_utf8(self.s.get(self.i..self.i + hex)?).ok()?, 16).ok()?;
            self.i += hex;
            out.extend(char::from_u32(n)?.to_string().as_bytes());
        }
    }
}
