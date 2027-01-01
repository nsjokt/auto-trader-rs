//! A strategy written in Python → the tree parse.rs makes of a Pine v6 script. Nothing is run: Python is only another way to write the same rule, and from the tree on both are one.
//! What differs is settled here: a name belongs to its whole function, not to the block that sets it first (scope) · `return` anywhere it can still be the last thing done (tail) · range() excludes its end and never turns round (looped).
use super::lex::{Tok, T};
use super::lower::each;
use super::parse::{Ex, Mode, Param, Sk, St, Tr, X};
use super::{table, Fail};
use std::collections::{BTreeSet, HashMap, HashSet};

type R<A> = Result<A, Fail>;
const OPS: [&str; 32] = ["->", ":=", "**", "//", "+=", "-=", "*=", "/=", "%=", "==", "!=", "<=", ">=", "<<", ">>", "+", "-", "*", "/", "%", "<", ">", "=", ":", ".", ",", "(", ")", "[", "]", "@", ";"];
/// Python this form does not have → what to write instead.
const NOT: [(&str, &str); 21] = [
    ("class", "a strategy file holds rules, not classes"), ("lambda", "write a def"), ("try", "nothing here raises an error that could be caught"), ("with", "files and connections cannot be opened"), ("raise", "leave it out — a value that is missing is na"),
    ("assert", "leave it out"), ("global", "a function gives its result with return"), ("nonlocal", "a function gives its result with return"), ("del", "leave it out"), ("yield", "use return"), ("async", "write a plain def"), ("await", "write a plain call"),
    ("match", "use if and elif"), ("is", "use == — and na(x) for a missing value"), ("in", "compare with == and or"), ("print", "leave it out, or plot(value, \"name\")"), ("open", "`open` is the opening price here, files cannot be read"), ("round", "use math.round(x) — halves go up, not to the even number"),
    ("sum", "use math.sum(x, length)"), ("exec", "leave it out"), ("eval", "leave it out"),
];
fn instead(w: &str) -> Option<String> { NOT.iter().find(|x| x.0 == w).map(|x| format!("{w}: not in a strategy file — {}", x.1)) }

pub fn lex(src: &str) -> R<Vec<Tok>> {
    let c: Vec<char> = src.trim_start_matches('\u{feff}').replace("\r\n", "\n").chars().collect();
    let (mut out, mut dents, mut open, mut line, mut i, mut fresh): (Vec<Tok>, Vec<usize>, Vec<u32>, u32, usize, bool) = (vec![], vec![0], vec![], 1, 0, true);
    while i < c.len() {
        if fresh {
            let st = i;
            while i < c.len() && c[i] == ' ' { i += 1 }
            if c.get(i) == Some(&'\t') { return Err(Fail::new(line, "a tab at the beginning of a line — indent with spaces")) }
            fresh = false;
            if i < c.len() && c[i] != '\n' && c[i] != '#' {
                let w = i - st;
                if w > *dents.last().expect("starts with 0") { if out.is_empty() { return Err(Fail::new(line, "syntax: the first line is indented")) } dents.push(w); out.push(Tok { t: T::In, line }) }
                while w < *dents.last().expect("starts with 0") { dents.pop(); out.push(Tok { t: T::Out, line }) }
                if w != *dents.last().expect("starts with 0") { return Err(Fail::new(line, "syntax: this indentation fits no line above")) }
            }
            continue;
        }
        let ch = c[i];
        match ch {
            '\n' => { if open.is_empty() { if out.last().is_some_and(|t| !matches!(t.t, T::Nl | T::In | T::Out)) { out.push(Tok { t: T::Nl, line }) } fresh = true } line += 1; i += 1; continue }
            '#' => { while i < c.len() && c[i] != '\n' { i += 1 } continue }
            '\\' if c.get(i + 1) == Some(&'\n') => { i += 2; line += 1; continue }
            _ if ch.is_whitespace() => { i += 1; continue }
            '"' | '\'' => {
                let long = c[i..].starts_with(&[ch; 3]);
                let (n, l0) = (if long { 3 } else { 1 }, line);
                i += n;
                let mut s = String::new();
                loop {
                    match c.get(i) {
                        None => return Err(Fail::new(l0, "a quote that is not closed")),
                        Some('\n') if !long => return Err(Fail::new(l0, "a quote that is not closed")),
                        Some('\\') => { match c.get(i + 1) { Some('n') => s.push('\n'), Some('t') => s.push('\t'), Some(x @ ('\\' | '\'' | '"')) => s.push(*x), Some('\n') => line += 1, Some('u') => { let h = c.get(i + 2..i + 6).and_then(|h| u32::from_str_radix(&h.iter().collect::<String>(), 16).ok()).and_then(char::from_u32); s.push(h.ok_or_else(|| Fail::new(line, "\\u in a text needs four hexadecimal digits"))?); i += 4 } _ => return Err(Fail::new(line, "a backslash in a text: only \\n \\t \\u \\\\ \\' and \\\" are known")) } i += 2 }
                        Some(x) if *x == ch && (!long || c[i..].starts_with(&[ch; 3])) => { i += n; break }
                        Some(x) => { line += u32::from(*x == '\n'); s.push(*x); i += 1 }
                    }
                }
                out.push(Tok { t: T::Str(s), line: l0 });
                continue;
            }
            _ => {}
        }
        let st = i;
        if ch.is_ascii_digit() || ch == '.' && c.get(i + 1).is_some_and(char::is_ascii_digit) {
            while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '.' || c[i] == '_' || "+-".contains(c[i]) && matches!(c[i - 1], 'e' | 'E') && c[st..i].iter().all(|x| x.is_ascii_digit() || "._eE".contains(*x))) { i += 1 }
            let s: String = c[st..i].iter().filter(|x| **x != '_').collect();
            let v = s.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| Fail::new(line, format!("number {s}")))?;
            out.push(Tok { t: T::Num(v, s.bytes().all(|b| b.is_ascii_digit())), line });
        } else if ch.is_alphabetic() || ch == '_' {
            while i < c.len() && (c[i].is_alphanumeric() || c[i] == '_') { i += 1 }
            let s: String = c[st..i].iter().collect();
            if matches!(c.get(i), Some('"' | '\'')) { return Err(Fail::new(line, format!("{s}\"…\": only plain texts — a text that is put together is not needed for a decision"))) }
            if !s.is_ascii() { return Err(Fail::new(line, format!("the name {s} — names use a to z, digits and _"))) }
            out.push(Tok { t: T::Name(s), line });
        } else {
            let op = OPS.iter().find(|o| c[i..].starts_with(&o.chars().collect::<Vec<_>>())).ok_or_else(|| Fail::new(line, match ch { '{' | '}' => "{ }: dictionaries and sets are not in a strategy file".into(), _ => format!("unknown character {ch:?}") }))?;
            let no = match *op { "**" => "** — use math.pow(a, b)", "//" => "// — use math.floor(a / b)", ":=" => ":= — set the variable on a line of its own", "<<" | ">>" => "<< and >> are not in a strategy file", ";" => "; — one statement on a line", _ => "" };
            if !no.is_empty() { return Err(Fail::new(line, no)) }
            match *op { "(" | "[" => open.push(line), ")" | "]" => if open.pop().is_none() { return Err(Fail::new(line, format!("syntax: {op} without its opening bracket"))) }, _ => {} }
            i += op.len();
            out.push(Tok { t: T::Op(op), line });
        }
    }
    if let Some(l) = open.pop() { return Err(Fail::new(l, "syntax: a bracket that is not closed")) }
    if out.last().is_some_and(|t| !matches!(t.t, T::Nl | T::Out)) { out.push(Tok { t: T::Nl, line }) }
    out.extend(dents[1..].iter().map(|_| Tok { t: T::Out, line }));
    out.push(Tok { t: T::End, line });
    Ok(out)
}

/// defs = names of the functions so far.
/// acts = the defs of the file that change an array, does = those that change one or send an order: nothing else a def does reaches outside it.
struct P { t: Vec<Tok>, i: usize, n: usize, defs: HashSet<String>, acts: HashSet<String>, does: HashSet<String> }
/// The defs of a file that call such a method, by themselves or through another def, wherever they stand.
fn acting(t: &[Tok], such: fn(&str) -> bool) -> HashSet<String> {
    let word = |k: usize| match t.get(k).map(|t| &t.t) { Some(T::Name(n)) => n.as_str(), _ => "" };
    let mut defs: HashMap<&str, Vec<usize>> = HashMap::new();
    for k in (0..t.len()).filter(|k| word(*k) == "def" && *k + 1 < t.len()) {
        let (mut deep, mut end) = (0, k + 2);
        while end < t.len() && !(deep == 0 && t[end].t == T::Nl && t.get(end + 1).map(|t| &t.t) != Some(&T::In)) { match t[end].t { T::In => deep += 1, T::Out => { deep -= 1; if deep == 0 { break } } _ => {} } end += 1 }
        defs.entry(word(k + 1)).or_default().extend(k + 2..end);
    }
    let mut out: HashSet<String> = HashSet::new();
    loop {
        let more: Vec<String> = defs.iter().filter(|(n, l)| !out.contains(**n) && l.iter().any(|k| {
            let before = |w: &str| t[*k - 1].t == T::Op("(") && word(*k - 2) == w;
            match &t[*k].t { T::Name(w) => if t[*k - 1].t == T::Op(".") { such(w) } else { out.contains(w) }, T::Str(w) => before("method_call") && such(w), _ => false }
        })).map(|x| x.0.to_string()).collect();
        if more.is_empty() { return out }
        out.extend(more);
    }
}
/// Names a call of which is read as Python's own (postfix, looped).
const BUILT_IN: [&str; 8] = ["abs", "max", "min", "len", "range", "enumerate", "method_call", "Color"];
fn name(n: &str, line: u32) -> X { X { e: Ex::Name(n.into()), line } }
fn num(v: f64, line: u32) -> X { X { e: Ex::Num(v, true), line } }
fn bin(o: &'static str, a: X, b: X) -> X { let line = a.line; X { e: Ex::Bin(o, Box::new(a), Box::new(b)), line } }
fn attr(ns: &str, n: &str, line: u32) -> X { X { e: Ex::Attr(Box::new(name(ns, line)), n.into()), line } }
/// What pine2pyne puts in front of a script with `for i = a to b` — looped() does what it does.
const HELPER: &str = "def _pine_range(a, b, step):\n    if na(a) or na(b):\n        return ()\n    a, b, step = int(a), int(b), abs(int(step)) or 1\n    return range(a, b + 1, step) if a <= b else range(a, b - 1, -step)\n";
/// `return x` until `tail` has found its place.
const RET: &str = "return";
fn ret(s: &St) -> bool { matches!(&s.k, Sk::Expr(X { e: Ex::Call(f, ..), .. }) if matches!(&f.e, Ex::Name(n) if n == RET)) }

/// The whole file. A file without its own strategy() or indicator() is a strategy.
pub fn parse(t: Vec<Tok>) -> R<Vec<St>> {
    let mut p = P { acts: acting(&t, table::changes), does: acting(&t, effect), t, i: 0, n: 0, defs: HashSet::new() };
    let mut out = vec![];
    while p.at(0) != &T::End { p.stmt(true, &mut out)? }
    if let Some(s) = out.iter().find(|s| holds(s)) { return Err(Fail::new(s.line, "return outside a def")) }
    let says = |s: &St| matches!(&s.k, Sk::Expr(X { e: Ex::Call(f, ..), .. }) if matches!(&f.e, Ex::Name(n) if n == "strategy" || n == "indicator"));
    if !out.iter().any(says) { out.insert(0, St { k: Sk::Expr(X { e: Ex::Call(Box::new(name("strategy", 1)), vec![], vec![(None, X { e: Ex::Str("strategy".into()), line: 1 })]), line: 1 }), line: 1 }) }
    let mut set = None;
    each(&out, &mut |_| {}, &mut |s| if sets(std::slice::from_ref(s)).contains("na") { set = Some(s.line) });
    if let Some(l) = set { return Err(Fail::new(l, NA)) }
    Scope::new(&[]).block(out, &HashSet::new())
}
fn effect(m: &str) -> bool { table::changes(m) || table::orders(m) }
const NA: &str = "na is the missing value (None) — give the variable another name";
impl P {
    fn at(&self, k: usize) -> &T { self.t.get(self.i + k).map_or(&T::End, |t| &t.t) }
    fn line(&self) -> u32 { self.t[self.i.min(self.t.len() - 1)].line }
    fn fail<A>(&self, why: impl Into<String>) -> R<A> { Err(Fail::new(self.line(), why)) }
    fn is(&self, o: &str) -> bool { matches!(self.at(0), T::Op(x) if *x == o) }
    fn eat(&mut self, o: &str) -> bool { let y = self.is(o); self.i += usize::from(y); y }
    fn word(&self, w: &str) -> bool { matches!(self.at(0), T::Name(x) if x == w) }
    fn eat_word(&mut self, w: &str) -> bool { let y = self.word(w); self.i += usize::from(y); y }
    fn found<A>(&self, want: &str) -> R<A> {
        let c = match self.at(0) { T::Nl | T::End => "the end of the line".into(), T::In | T::Out => "another indentation".into(), T::Name(n) => if let Some(w) = instead(n) { return self.fail(w) } else { n.clone() }, T::Op(o) => format!("{o:?}"), T::Num(v, _) => v.to_string(), T::Str(s) => format!("{s:?}"), T::Color => "a color".into() };
        self.fail(format!("syntax: {want} expected, found {c}"))
    }
    fn need(&mut self, o: &str) -> R<()> { if self.eat(o) { Ok(()) } else { self.found(&format!("{o:?}")) } }
    fn name(&mut self) -> R<String> { if let T::Name(n) = self.at(0) { let n = n.clone(); self.i += 1; Ok(n) } else { self.found("a name") } }
    fn end(&mut self) -> R<()> { if self.at(0) == &T::Nl { self.i += 1; Ok(()) } else { self.found("the end of the line") } }
    fn tmp(&mut self, what: &str) -> String { self.n += 1; format!("{what}_{}__", self.n) }

    /// After `:` — an indented block, or one statement on the same line.
    fn block(&mut self) -> R<Vec<St>> {
        self.need(":")?;
        let mut out = vec![];
        if self.at(0) != &T::Nl { self.stmt(false, &mut out)?; return Ok(out) }
        self.i += 1;
        if self.at(0) != &T::In { return self.fail("syntax: an indented block is needed") }
        self.i += 1;
        while self.at(0) != &T::Out { self.stmt(false, &mut out)? }
        self.i += 1;
        Ok(out)
    }
    fn stmt(&mut self, top: bool, out: &mut Vec<St>) -> R<()> {
        let line = self.line();
        let mut put = |k| out.push(St { k, line });
        if self.is("@") { return self.main(out) }
        if let (T::Str(_), T::Nl) = (self.at(0), self.at(1)) { self.i += 2; return Ok(()) }      // a docstring
        if let T::Name(w) = self.at(0).clone() {
            match w.as_str() {
                "import" | "from" => return self.import(),
                "if" => { let s = self.branch()?; put(s.k); return Ok(()) }
                "while" => { self.i += 1; let c = self.expr()?; put(Sk::While { c, body: self.block()? }); return Ok(()) }
                "for" => return self.looped(out),
                "def" => {
                    if matches!(self.at(1), T::Name(n) if n == "_pine_range") {
                        let l = lex(HELPER)?;
                        let same = l.iter().take_while(|t| t.t != T::End).enumerate().all(|(k, t)| self.at(k) == &t.t);
                        if !same { return self.fail("_pine_range is the name of the loop helper pine2pyne writes, and this is not it — use another name") }
                        self.i += l.len() - 1;
                        return Ok(());
                    }
                    if !top { return self.fail("a def inside a block or another def — write it at the left edge") }
                    let (n, params, body) = self.def()?;
                    if n == "main" { return self.unpack(params, body, out) }
                    out.push(St { k: self.function(n, params, body, line)?, line });
                    return Ok(());
                }
                "pass" | "break" | "continue" => { self.i += 1; match w.as_str() { "break" => put(Sk::Break), "continue" => put(Sk::Continue), _ => {} } return self.end() }
                RET => {
                    self.i += 1;
                    if self.at(0) == &T::Nl { return self.fail("return without a value") }
                    let v = self.tuple()?;
                    put(Sk::Expr(X { e: Ex::Call(Box::new(name(RET, line)), vec![], vec![(None, v)]), line }));
                    return self.end();
                }
                "else" | "elif" => return self.fail(format!("syntax: {w} without its if")),
                "print" => return self.found(""),
                _ => {}
            }
        }
        let to = self.tuple()?;
        if let (Ex::Name(n), true) = (&to.e, self.is(":")) {
            self.i += 1;
            let (mode, ty) = self.ty()?;
            if !self.eat("=") { return self.fail(format!("{n} has a type and no value — give it one, na when there is none yet")) }
            put(Sk::Decl { mode, ty, name: n.clone(), val: self.tuple()? });
            return self.end();
        }
        if self.eat("=") {
            let val = self.tuple()?;
            if self.is("=") { return self.fail("a = b = c — one variable on a line") }
            match to.e {
                Ex::Tuple(v) => { let l = v.into_iter().map(|x| if let Ex::Name(n) = x.e { Ok(n) } else { Err(Fail::new(line, "several results go into plain names")) }).collect::<R<Vec<_>>>()?; put(Sk::Tuple { names: l, val }) }
                Ex::Index(..) => return Err(Fail::new(line, "x[1] is the value of an earlier bar and cannot be set")),
                _ => put(Sk::Assign { to, op: ":=", val }),
            }
            return self.end();
        }
        for op in ["+=", "-=", "*=", "/=", "%="] { if self.eat(op) { put(Sk::Assign { to, op, val: self.expr()? }); return self.end() } }
        if matches!(to.e, Ex::Name(_)) { return self.end() }      // pine2pyne leaves the value of a branch behind
        if !matches!(to.e, Ex::Call(..)) { return Err(Fail::new(line, "a line that does nothing")) }
        put(Sk::Expr(to));
        self.end()
    }
    fn import(&mut self) -> R<()> {
        let line = self.line();
        let mut w = vec![];
        while self.at(0) != &T::Nl { if let T::Name(n) = self.at(0) { w.push(n.clone()) } self.i += 1 }
        self.i += 1;
        if w.first().is_some_and(|x| x == "from") && w.get(1).is_some_and(|x| x == "pynecore") && !w.iter().any(|x| x == "as" || x == "core") { return Ok(()) }      // the names of Pine — known here without it
        Err(Fail::new(line, format!("import {} — a strategy file is translated, not run: write the rule with ta.* and close[1]", w.get(1).map_or("", String::as_str))))
    }
    fn branch(&mut self) -> R<St> {
        let line = self.line();
        self.i += 1;
        let (c, a) = (self.expr()?, self.block()?);
        let b = if self.word("elif") { vec![self.branch()?] } else if self.eat_word("else") { self.block()? } else { vec![] };
        Ok(St { k: Sk::If { c, a, b }, line })
    }
    /// `range` leaves its end out, takes its limits once and does nothing when the start is past the end; Pine's `to` includes the end, looks at it anew every round and turns round by itself.
    fn looped(&mut self, out: &mut Vec<St>) -> R<()> {
        let line = self.line();
        self.i += 1;
        let mut names = vec![self.name()?];
        while self.eat(",") { names.push(self.name()?) }
        if !self.eat_word("in") { return self.found("in") }
        let over = self.expr()?;
        let body = self.block()?;
        if self.word("else") { return self.fail("else after a loop") }
        let st = |k| St { k, line };
        let (f, mut a) = match over.e { Ex::Call(f, _, a) => (f, a), e => { let s = self.walk(names, X { e, line }, body, line, false); out.extend(s); return Ok(()) } };
        let kind = match &f.e { Ex::Name(n) if a.iter().all(|x| x.0.is_none()) => n.clone(), _ => String::new() };
        if kind == "enumerate" && a.len() == 1 && names.len() == 2 { let s = self.walk(names, a.remove(0).1, body, line, true); out.extend(s); return Ok(()) }
        if !(kind == "range" && (1..=3).contains(&a.len()) || kind == "_pine_range" && a.len() == 3) || names.len() != 1 {
            if kind == "range" || kind == "_pine_range" || kind == "enumerate" || kind == "zip" { return Err(Fail::new(line, format!("for … in {kind}(…): written as `for k in range(a, b, step)`, `for x in list` or `for i, x in enumerate(list)`"))) }
            let s = self.walk(names, X { e: Ex::Call(f, vec![], a), line }, body, line, false);
            out.extend(s);
            return Ok(());
        }
        let var = names.remove(0);
        let mut v = a.into_iter().map(|x| x.1);
        let (from, to, by) = match v.len() { 1 => (num(0.0, line), v.next(), None), _ => (v.next().expect("counted"), v.next(), v.next()) };
        let to = to.expect("counted");
        if kind == "_pine_range" { out.push(st(Sk::For { var, from, to, by, body })); return Ok(()) }
        let by = by.map_or(Ok(1.0), |x| lit(&x).filter(|v| *v != 0.0 && v.fract() == 0.0).ok_or_else(|| Fail::new(line, "the step of range() is a whole number written out, not 0")))?;
        let last = |to: X| match lit(&to) { Some(v) => X { e: neg(v - by.signum()), line }, None => bin(if by > 0.0 { "-" } else { "+" }, to, num(1.0, line)) };
        let step = |by: f64| if by.abs() == 1.0 { None } else { Some(num(by.abs(), line)) };
        if let (Some(a), Some(b)) = (lit(&from), lit(&to)) { if (b - a) * by > 0.0 { out.push(st(Sk::For { var, from, to: last(to), by: step(by), body })); return Ok(()) } }
        let (a, b) = (self.tmp("from"), self.tmp("to"));
        for (n, val) in [(&a, from), (&b, to)] { out.push(st(Sk::Decl { mode: Mode::Plain, ty: None, name: n.clone(), val })) }
        let (a, b) = (name(&a, line), name(&b, line));
        out.push(st(Sk::If { c: bin(if by > 0.0 { "<" } else { ">" }, a.clone(), b.clone()), a: vec![st(Sk::For { var, from: a, to: last(b), by: step(by), body })], b: vec![] }));
        Ok(())
    }
    /// Does something in it change an array, by itself or in a def it calls.
    fn act(&self, b: &[St]) -> bool { Self::calls(b, table::changes, &self.acts) }
    fn calls(b: &[St], such: fn(&str) -> bool, defs: &HashSet<String>) -> bool {
        let mut y = false;
        each(b, &mut |x| if let Ex::Call(f, ..) = &x.e {
            y |= match &f.e { Ex::Attr(_, m) => such(m), Ex::Name(n) => defs.contains(n), _ => false };
        }, &mut |_| {});
        y
    }
    /// `for x in list`. Python looks at the list itself in every round, Pine's for…in walks the list as it was: where the loop may change a list it is written out.
    fn walk(&mut self, mut names: Vec<String>, over: X, body: Vec<St>, line: u32, count: bool) -> Vec<St> {
        let st = |k| St { k, line };
        if !self.act(&body) || names.len() != 1 + usize::from(count) { return vec![st(Sk::ForIn { names, over, body })] }
        let (l, i) = (self.tmp("list"), self.tmp("at"));
        let of = |f: &str, a: Vec<X>| X { e: Ex::Call(Box::new(attr("array", f, line)), vec![], a.into_iter().map(|x| (None, x)).collect()), line };
        let set = |n: &str, val| st(Sk::Assign { to: name(n, line), op: ":=", val });
        let next = bin("+", name(&i, line), num(1.0, line));
        let mut round = vec![set(&i, next.clone())];
        if count { round.push(set(&names.remove(0), name(&i, line))) }
        round.push(set(&names[0], of("get", vec![name(&l, line), name(&i, line)])));
        round.extend(body);
        vec![set(&l, over), set(&i, X { e: neg(-1.0), line }), st(Sk::While { c: bin("<", next, of("size", vec![name(&l, line)])), body: round })]
    }
    #[allow(clippy::type_complexity)]
    fn def(&mut self) -> R<(String, Vec<Param>, Vec<St>)> {
        self.i += 1;
        let n = self.name()?;
        if n == "na" || BUILT_IN.contains(&n.as_str()) { return self.fail(format!("def {n}: {n}() is known here already — give it another name")) }
        if !self.defs.insert(n.clone()) { return self.fail(format!("{n} is defined twice — keep one")) }
        self.need("(")?;
        let mut params = vec![];
        while !self.eat(")") {
            if self.is("*") || self.is("**") { return self.fail("* in the parameters — name each one") }
            let name = self.name()?;
            if name == "na" { return self.fail(NA) }
            let ty = if self.eat(":") { let (m, t) = self.ty()?; if m != Mode::Plain { return self.fail("a parameter cannot be Persistent") } t } else { None };
            let line = self.line();
            let def = if self.eat("=") { Some(self.expr()?) } else { None };
            // Python works a default out once, where the def stands; the call would do it again at every call
            if n != "main" && def.as_ref().is_some_and(|x| lit(x).is_none() && !matches!(x.e, Ex::Str(_) | Ex::Name(_) | Ex::Attr(..) | Ex::Color)) { return Err(Fail::new(line, format!("{name}=…: a default is a plain value — pass anything worked out in the call"))) }
            params.push(Param { name, ty, def });
            if !self.eat(",") && !self.is(")") { return self.found("\",\" or \")\"") }
        }
        if self.eat("->") { self.ty()?; }
        // main holds the script itself: a def inside it is one of the file
        let line = self.line();
        self.need(":")?;
        if self.at(0) != &T::Nl { self.i -= 1; return Ok((n, params, self.block()?)) }
        self.i += 1;
        if self.at(0) != &T::In { return Err(Fail::new(line, "syntax: an indented block is needed")) }
        self.i += 1;
        let mut body = vec![];
        while self.at(0) != &T::Out { self.stmt(n == "main", &mut body)? }
        self.i += 1;
        Ok((n, params, body))
    }
    fn function(&self, name: String, params: Vec<Param>, body: Vec<St>, line: u32) -> R<Sk> {
        let body = if body.iter().any(holds) { tail(body, &name, line)? } else { let mut b = body; b.push(St { k: Sk::Expr(X { e: Ex::Name("na".into()), line }), line }); b };
        Ok(Sk::Fn { name, method: false, params, body })
    }
    /// `@script.strategy(…)` over `def main(…)` = the declaration, then main's inputs, then its lines as the script.
    fn main(&mut self, out: &mut Vec<St>) -> R<()> {
        let line = self.line();
        self.i += 1;
        let e = self.expr()?;
        self.end()?;
        let Ex::Call(f, g, a) = e.e else { return Err(Fail::new(line, "@…: only @script.strategy(…) and @script.indicator(…) over def main")) };
        let kind = match &f.e { Ex::Attr(s, k) if matches!(&s.e, Ex::Name(n) if n == "script") && (k == "strategy" || k == "indicator") => k.clone(), _ => return Err(Fail::new(line, "@…: only @script.strategy(…) and @script.indicator(…) over def main")) };
        if !(self.word("def") && matches!(self.at(1), T::Name(n) if n == "main")) { return self.fail("@script.… stands over def main") }
        out.push(St { k: Sk::Expr(X { e: Ex::Call(Box::new(name(&kind, line)), g, a), line }), line });
        let (_, params, body) = self.def()?;
        self.unpack(params, body, out)
    }
    fn unpack(&self, params: Vec<Param>, body: Vec<St>, out: &mut Vec<St>) -> R<()> {
        for p in params {
            let Some(val) = p.def else { return self.fail(format!("main({}): an input needs a value, for example input.int(14)", p.name)) };
            out.push(St { line: val.line, k: Sk::Decl { mode: Mode::Plain, ty: p.ty, name: p.name, val } });
        }
        out.extend(body);
        Ok(())
    }
    /// A type: float · int · bool · str · list[…] · Series[…] · Persistent[…].
    fn ty(&mut self) -> R<(Mode, Option<Tr>)> {
        let n = self.name()?;
        let inner = if self.eat("[") { let t = self.ty()?; self.need("]")?; Some(t) } else { None };
        let t = |n: &str, args| Some(Tr { name: n.into(), args });
        Ok(match (n.as_str(), inner) {
            ("float" | "int" | "bool", None) => (Mode::Plain, t(&n, vec![])),
            ("str", None) => (Mode::Plain, t("string", vec![])),
            ("Color" | "Line" | "Label" | "Box" | "Table", None) => (Mode::Plain, t(&n.to_lowercase(), vec![])),
            ("list" | "dict", None) => (Mode::Plain, None),
            ("list", Some((Mode::Plain, a))) => (Mode::Plain, t("array", a.into_iter().collect())),
            ("Series", Some((Mode::Plain, a))) => (Mode::Plain, a),
            ("Persistent" | "PersistentSeries", Some((Mode::Plain, a))) => (Mode::Var, a),
            _ => return self.fail(format!("the type {n} — known: float, int, bool, str, list[float], Series[float], Persistent[float]")),
        })
    }

    fn tuple(&mut self) -> R<X> {
        let line = self.line();
        let e = self.expr()?;
        if !self.is(",") { return Ok(e) }
        let mut v = vec![e];
        while self.eat(",") { if matches!(self.at(0), T::Nl) || self.is("=") { break } v.push(self.expr()?) }
        Ok(X { e: Ex::Tuple(v), line })
    }
    fn expr(&mut self) -> R<X> {
        let line = self.line();
        let a = self.logic(0)?;
        if !self.eat_word("if") { return Ok(a) }
        let c = self.logic(0)?;
        if !self.eat_word("else") { return self.found("else") }
        let b = self.expr()?;
        Ok(X { e: Ex::Tern(Box::new(c), Box::new(a), Box::new(b)), line })
    }
    fn logic(&mut self, lv: usize) -> R<X> {
        let w = ["or", "and"][lv];
        let next = |p: &mut P| if lv == 0 { p.logic(1) } else { p.not() };
        let mut l = next(self)?;
        while self.eat_word(w) { l = bin(w, l, next(self)?) }
        Ok(l)
    }
    /// `not a == b` is not (a == b) — in Pine it would be (not a) == b.
    fn not(&mut self) -> R<X> {
        let line = self.line();
        if self.eat_word("not") { return Ok(X { e: Ex::Un("not", Box::new(self.not()?)), line }) }
        const CMP: [&str; 6] = ["==", "!=", "<=", ">=", "<", ">"];
        let from = self.i;
        let l = self.sum(0)?;
        let Some(o) = CMP.iter().find(|o| self.is(o)) else { return Ok(l) };
        self.i += 1;
        let r = self.sum(0)?;
        if (from..self.i).any(|k| matches!(&self.t[k].t, T::Name(n) if n == "None")) { return Err(Fail::new(line, "a comparison with None is never true here — use na(x)")) }
        if CMP.iter().any(|o| self.is(o)) { return self.fail("a < b < c — write a < b and b < c") }
        Ok(bin(o, l, r))
    }
    fn sum(&mut self, lv: usize) -> R<X> {
        const LV: [&[&str]; 2] = [&["+", "-"], &["*", "/", "%"]];
        if lv == 2 {
            let line = self.line();
            for o in ["-", "+"] { if self.eat(o) { return Ok(X { e: Ex::Un(o, Box::new(self.sum(2)?)), line }) } }
            return self.postfix();
        }
        let mut l = self.sum(lv + 1)?;
        while let Some(o) = LV[lv].iter().find(|o| self.is(o)) { self.i += 1; l = bin(o, l, self.sum(lv + 1)?) }
        Ok(l)
    }
    fn postfix(&mut self) -> R<X> {
        let line = self.line();
        let mut e = match self.at(0).clone() {
            T::Num(v, i) => { self.i += 1; Ex::Num(v, i) }
            T::Str(s) => { self.i += 1; if matches!(self.at(0), T::Str(_)) { return self.fail("two texts next to each other") } Ex::Str(s) }
            T::Name(n) => {
                let call = matches!(self.at(1), T::Op("("));
                if let (Some(w), true) = (instead(&n), call || !["open", "round", "sum", "match", "print", "exec", "eval"].contains(&n.as_str())) { return self.fail(w) }
                if ["if", "else", "elif", "for", "while", "def", "return", "and", "or", "not", "import", "from", "pass", "break", "continue"].contains(&n.as_str()) { return self.found("an expression") }
                self.i += 1;
                match n.as_str() { "True" => Ex::Name("true".into()), "False" => Ex::Name("false".into()), "None" => Ex::Name("na".into()), "abs" | "max" | "min" if call => attr("math", &n, line).e, "string" if self.is(".") => Ex::Name("str".into()), _ => Ex::Name(n) }
            }
            T::Op("(") => { self.i += 1; let e = self.tuple()?; self.need(")")?; e.e }
            T::Op("[") => {
                self.i += 1;
                let mut v = vec![];
                while !self.eat("]") { v.push(self.expr()?); if self.word("for") { return self.fail("[… for …] — write the loop out") } if !self.eat(",") && !self.is("]") { return self.found("\",\" or \"]\"") } }
                Ex::Tuple(v)
            }
            _ => return self.found("an expression"),
        };
        loop {
            let x = |e| Box::new(X { e, line });
            if self.eat(".") {
                let n = self.name()?;
                if n == "remove" && self.is("(") && !matches!(&e, Ex::Name(a) if a == "array") { return self.fail("x.remove(v) takes out the value v in Python, here it would be the place — write array.remove(x, place)") }
                // Python cannot read `array.from`, PyneCore calls it from_items
                let n = if n == "from_items" && matches!(&e, Ex::Name(a) if a == "array") { "from".into() } else { n };
                e = Ex::Attr(x(e), n);
                continue;
            }
            if self.eat("[") {
                let k = self.expr()?;
                if self.is(":") { return self.fail("x[a:b] — one value at a time: x[1] is the value one bar ago") }
                self.need("]")?;
                if lit(&k).is_some_and(|v| v < 0.0) { return self.fail("x[-1]: a bar that has not come yet — x[1] is the bar before") }
                e = Ex::Index(x(e), Box::new(k));
                continue;
            }
            if !self.is("(") { return Ok(X { e, line }) }
            // the check for symbols (symbols() in mod.rs) reads the name in front of the bracket
            if self.t[self.i - 1].t == T::Op(")") { return self.fail("(…)(…) — call a function by its name") }
            self.i += 1;
            // acting() looks for the name right behind the bracket
            if matches!(&e, Ex::Name(n) if n == "method_call") && !matches!((self.at(0), self.at(1)), (T::Str(_) | T::Name(_), T::Op("," | ")" | "."))) { return self.fail("method_call(…) — write its name first, as it is: method_call('push', x, …)") }
            let mut a = vec![];
            while !self.eat(")") {
                if self.is("*") { return self.fail("* in a call — write each argument") }
                let kw = if matches!((self.at(0), self.at(1)), (T::Name(_), T::Op("="))) { let n = self.name()?; self.i += 1; Some(n) } else { None };
                a.push((kw, self.expr()?));
                if self.word("for") { return self.fail("(… for …) — write the loop out") }
                if !self.eat(",") && !self.is(")") { return self.found("\",\" or \")\"") }
            }
            // Python works arguments out as they are written, here it is done in the order of the parameters
            if a.iter().any(|x| x.0.is_some()) {
                let of = |x: &X| [St { k: Sk::Expr(x.clone()), line }];
                let calls = |x: &X| { let mut y = false; each(&of(x), &mut |x| y |= matches!(x.e, Ex::Call(..)), &mut |_| {}); y };
                if a.iter().any(|x| Self::calls(&of(&x.1), effect, &self.does)) && a.iter().filter(|x| calls(&x.1)).count() > 1 { return self.fail("an argument that changes an array or sends an order next to another that is worked out — do it on a line of its own before the call") }
            }
            // pine2pyne writes a.push(x) as method_call('push', a, x)
            let known = match &e { Ex::Name(n) if n == "method_call" && a.len() > 1 => 2, Ex::Name(n) if n == "len" && a.len() == 1 => 1, Ex::Name(n) if n == "Color" => 0, _ => 3 };
            if let (2, Ex::Attr(..)) = (known, a.first().map_or(&Ex::Color, |x| &x.1.e)) { return self.fail("method_call(a.b, …) — write a.b(…)") }
            if let (2, Some(Ex::Name(o))) = (known, a.get(1).map(|x| &x.1.e)) { if ["request", "input", "ticker"].contains(&o.as_str()) { return self.fail(format!("method_call(…, {o}) — write {o}.name(…)")) } }
            e = match known {
                2 => { let (m, o) = (a.remove(0).1, a.remove(0)); match m.e { Ex::Str(m) => Ex::Call(x(Ex::Attr(Box::new(o.1), m)), vec![], a), _ => { a.insert(0, o); Ex::Call(Box::new(m), vec![], a) } } }
                1 => Ex::Call(x(Ex::Attr(Box::new(a.remove(0).1), "size".into())), vec![], vec![]),
                0 => Ex::Color,
                _ => Ex::Call(x(e), vec![], a),
            };
        }
    }
}
/// A number written out.
fn lit(x: &X) -> Option<f64> { match &x.e { Ex::Num(v, _) => Some(*v), Ex::Un("-", a) => lit(a).map(|v| -v), _ => None } }
fn neg(v: f64) -> Ex { if v < 0.0 { Ex::Un("-", Box::new(X { e: Ex::Num(-v, true), line: 0 })) } else { Ex::Num(v, true) } }

/// Is there a `return` in it.
fn holds(s: &St) -> bool { let mut y = false; each(std::slice::from_ref(s), &mut |_| {}, &mut |s| y |= ret(s)); y }
/// Every `return` becomes the last value of its branch: what comes after `if c: return a` is the other branch. A function whose rest would be needed twice, or that can end without a value, is refused.
fn tail(mut b: Vec<St>, f: &str, line: u32) -> R<Vec<St>> {
    let Some(i) = b.iter().position(holds) else { return Err(Fail::new(b.last().map_or(line, |s| s.line), format!("{f}() can end here without a return"))) };
    let rest = b.split_off(i + 1);
    let s = b.pop().expect("found");
    let at = s.line;
    let k = match s.k {
        Sk::Expr(X { e: Ex::Call(_, _, mut a), .. }) => { if let Some(r) = rest.first() { return Err(Fail::new(r.line, "nothing after a return is ever done")) } Sk::Expr(a.remove(0).1) }
        Sk::If { c, mut a, b: mut e } => {
            if let (true, Some(r)) = (ends(&a) && ends(&e), rest.first()) { return Err(Fail::new(r.line, "nothing after a return is ever done")) }
            let calls = |s: &St| { let mut n = 0; each(std::slice::from_ref(s), &mut |x| n += usize::from(match &x.e { Ex::Call(..) => true, Ex::Index(a, _) => !matches!(a.e, Ex::Name(_)), _ => false }), &mut |_| {}); n };
            let plain = matches!(&rest[..], [s] if ret(s) && calls(s) == 1);      // no call but the return itself and no look back at an expression: nothing with a memory of its own, so it can stand in both branches
            let mut rest = Some(rest);
            for x in [&mut a, &mut e] {
                if ends(x) { continue }
                let Some(r) = (if plain { rest.clone() } else { rest.take() }) else { return Err(Fail::new(at, format!("{f}(): too many ways through — keep the result in a variable and write one return at the end"))) };
                x.extend(r);
            }
            Sk::If { c, a: tail(a, f, at)?, b: tail(e, f, at)? }
        }
        _ => return Err(Fail::new(at, "return inside a loop — keep the result in a variable, use break, and return it at the end")),
    };
    b.push(St { k, line: at });
    Ok(b)
}
/// Does every way through it end with a return.
fn ends(b: &[St]) -> bool { b.last().is_some_and(|s| ret(s) || matches!(&s.k, Sk::If { a, b, .. } if ends(a) && ends(b))) }

/// Every name set in these statements, wherever it is (loop variables too).
fn sets(b: &[St]) -> BTreeSet<String> {
    let mut n = BTreeSet::new();
    each(b, &mut |_| {}, &mut |s| match &s.k {
        Sk::Assign { to: X { e: Ex::Name(x), .. }, .. } | Sk::Decl { name: x, .. } | Sk::For { var: x, .. } => { n.insert(x.clone()); }
        Sk::Tuple { names, .. } | Sk::ForIn { names, .. } => n.extend(names.iter().cloned()),
        _ => {}
    });
    n
}
/// Every name read or set again in these statements.
fn names(b: &[St]) -> HashSet<String> { let mut n = HashSet::new(); each(b, &mut |x| if let Ex::Name(s) = &x.e { n.insert(s.clone()); }, &mut |_| {}); n }

/// Python has one scope for a whole function, Pine one for each block. A name set in a block and used after it is declared (na) in front of the block; one that is read where it may have no value is refused, as is all that would quietly read another value.
#[derive(Default)]
struct Scope {
    /// Declared, block by block.
    seen: Vec<HashSet<String>>,
    /// May have no value here → the line of the block that sets it.
    unset: HashMap<String, u32>,
    /// Set for the first time inside the block we stand in: its past would be the past of that block.
    inner: HashSet<String>,
    /// Read by a def above from outside itself → the line of that def.
    used: HashMap<String, u32>,
    /// Read so far outside the defs, or by a def used so far.
    had: HashSet<String>,
    /// What each def reads from outside itself.
    free: HashMap<String, Vec<String>>,
}
impl Scope {
    fn new(params: &[Param]) -> Scope { Scope { seen: vec![params.iter().map(|p| p.name.clone()).collect()], ..Default::default() } }
    fn sees(&self, n: &str) -> bool { self.seen.iter().any(|s| s.contains(n)) }
    fn read(&mut self, line: u32, x: &X) -> R<()> {
        let mut bad = None;
        each(&[St { k: Sk::Expr(x.clone()), line }], &mut |x| match &x.e {
            Ex::Name(n) => if let Some(l) = self.unset.get(n) { bad = Some(format!("{n} may have no value here (it is set only on some ways, in the block at line {l}) — give it one before that block")) },
            Ex::Index(a, _) => if let Ex::Name(n) = &a.e { if self.inner.contains(n) { bad = Some(format!("{n}[…]: {n} is set for the first time inside this block and has no past — set it before the block")) } },
            _ => {}
        }, &mut |_| {});
        let mut new: Vec<String> = names(&[St { k: Sk::Expr(x.clone()), line }]).into_iter().collect();
        while let Some(n) = new.pop() { if self.had.insert(n.clone()) { new.extend(self.free.get(&n).into_iter().flatten().cloned()) } }
        bad.map_or(Ok(()), |w| Err(Fail::new(line, w)))
    }
    /// `n` gets a value on this line → true when it has to be declared.
    fn set(&mut self, n: &str, line: u32) -> R<bool> {
        self.unset.remove(n);
        if self.sees(n) { return Ok(false) }
        if let Some(l) = self.used.get(n) { return Err(Fail::new(line, format!("{n} is read by the def at line {l} and set only here — set it above that def"))) }
        self.seen.last_mut().expect("scope").insert(n.into());
        if self.seen.len() > 1 { self.inner.insert(n.into()); }
        Ok(true)
    }
    /// Names a block will set and nothing has set yet: declared here when they are used after it.
    fn front(&mut self, line: u32, of: BTreeSet<String>, later: &HashSet<String>, out: &mut Vec<St>) -> R<()> {
        for n in of {
            if self.sees(&n) { continue }
            if later.contains(&n) { self.set(&n, line)?; out.push(St { k: Sk::Decl { mode: Mode::Plain, ty: None, name: n.clone(), val: name("na", line) }, line }) }
            self.unset.insert(n, line);
        }
        Ok(())
    }
    fn branch(&mut self, b: Vec<St>, vars: &[String], after: &HashSet<String>) -> R<Vec<St>> {
        for v in vars { self.unset.remove(v); }
        self.seen.push(vars.iter().cloned().collect());
        let b = self.block(b, after)?;
        for n in self.seen.pop().expect("scope") { self.inner.remove(&n); }
        Ok(b)
    }
    /// A loop may run no round at all: after it only what had a value before it has one. A loop variable that is a variable already keeps its last value in Python, and one the loop sets does not change the count: in Pine both would, so the loop counts with a name of its own.
    fn round(&mut self, mut body: Vec<St>, vars: &mut [String], line: u32, later: &HashSet<String>, out: &mut Vec<St>) -> R<Vec<St>> {
        let own = sets(&body);
        for v in vars.iter_mut().filter(|v| self.sees(v) || own.contains(*v)) {
            let own = format!("{v}_{line}__");
            body.insert(0, St { k: Sk::Assign { to: name(v, line), op: ":=", val: name(&own, line) }, line });
            *v = own;
        }
        let of: BTreeSet<String> = sets(&body).into_iter().filter(|n| !vars.contains(n)).collect();
        self.front(line, of, later, out)?;
        let mut was = self.unset.clone();
        let body = self.branch(body, vars, later)?;
        was.extend(vars.iter().map(|v| (v.clone(), line)));
        self.unset = was;
        Ok(body)
    }
    fn block(&mut self, b: Vec<St>, after: &HashSet<String>) -> R<Vec<St>> {
        let mut out = vec![];
        let mut b = std::collections::VecDeque::from(b);
        while let Some(St { k, line }) = b.pop_front() {
            let later = if matches!(k, Sk::If { .. } | Sk::For { .. } | Sk::ForIn { .. } | Sk::While { .. }) { let mut n = names(b.make_contiguous()); n.extend(after.iter().cloned()); n } else { HashSet::new() };
            let k = match k {
                Sk::Assign { to, op, val } => {
                    self.read(line, &val)?;
                    match &to.e {
                        Ex::Name(n) if op == ":=" => if self.set(n, line)? { Sk::Decl { mode: Mode::Plain, ty: None, name: n.clone(), val } } else { Sk::Assign { to, op, val } },
                        Ex::Name(n) if !self.sees(n) => return Err(Fail::new(line, format!("{n} {op}: {n} has no value yet"))),
                        Ex::Name(n) => { self.read(line, &to)?; self.set(n, line)?; Sk::Assign { to, op, val } }
                        _ => { self.read(line, &to)?; Sk::Assign { to, op, val } }
                    }
                }
                Sk::Decl { mode, ty, name: n, val } => {
                    self.read(line, &val)?;
                    if mode != Mode::Plain && self.seen.len() > 1 { return Err(Fail::new(line, format!("{n}: Persistent inside a block — write it before the block"))) }
                    if self.set(&n, line)? { Sk::Decl { mode, ty, name: n, val } } else if mode == Mode::Plain { Sk::Assign { to: name(&n, line), op: ":=", val } } else { return Err(Fail::new(line, format!("{n} is Persistent and has a value already"))) }
                }
                Sk::Tuple { names: l, val } => {
                    self.read(line, &val)?;
                    if l.iter().any(|n| self.sees(n)) {
                        let t: Vec<String> = l.iter().map(|n| format!("{n}_{line}__")).collect();
                        out.push(St { k: Sk::Tuple { names: t.clone(), val }, line });
                        for (n, t) in l.iter().zip(&t) { let val = name(t, line); out.push(St { k: if self.set(n, line)? { Sk::Decl { mode: Mode::Plain, ty: None, name: n.clone(), val } } else { Sk::Assign { to: name(n, line), op: ":=", val } }, line }) }
                        continue;
                    }
                    for n in &l { self.set(n, line)?; }
                    Sk::Tuple { names: l, val }
                }
                Sk::If { c, a, b: e } => {
                    self.read(line, &c)?;
                    self.front(line, sets(&a).into_iter().chain(sets(&e)).collect(), &later, &mut out)?;
                    let was = self.unset.clone();
                    let a = self.branch(a, &[], &later)?;
                    let one = std::mem::replace(&mut self.unset, was);
                    let e = self.branch(e, &[], &later)?;
                    self.unset.extend(one);
                    Sk::If { c, a, b: e }
                }
                Sk::For { mut var, from, to, by, body } => {
                    for x in [Some(&from), Some(&to), by.as_ref()].into_iter().flatten() { self.read(line, x)? }
                    let body = self.round(body, std::slice::from_mut(&mut var), line, &later, &mut out)?;
                    Sk::For { var, from, to, by, body }
                }
                Sk::ForIn { names: mut l, over, body } => { self.read(line, &over)?; let body = self.round(body, &mut l, line, &later, &mut out)?; Sk::ForIn { names: l, over, body } }
                Sk::While { c, body } => { self.read(line, &c)?; let body = self.round(body, &mut [], line, &later, &mut out)?; Sk::While { c, body } }
                Sk::Expr(x) => { self.read(line, &x)?; Sk::Expr(x) }
                Sk::Fn { name: n, method, params, body } => {
                    if self.had.contains(&n) { return Err(Fail::new(line, format!("{n} is used above its def — move the def up"))) }
                    for p in &params {
                        let Some(Ex::Name(d)) = p.def.as_ref().map(|x| if let Ex::Attr(o, _) = &x.e { &o.e } else { &x.e }) else { continue };
                        if self.sees(d) { return Err(Fail::new(line, format!("{}={d}: a default is a plain value, and {d} can change — pass it in the call", p.name))) }
                        self.used.insert(d.clone(), line);
                    }
                    let own = sets(&body);
                    let mut free: Vec<String> = names(&body).into_iter().filter(|x| !own.contains(x) && !params.iter().any(|p| p.name == *x)).collect();
                    free.sort();
                    let had = self.had.clone();
                    for x in &free { self.read(line, &name(x, line))? }
                    self.had = had;      // Python looks these up when the def is used
                    self.free.insert(n.clone(), free.clone());
                    let mut s = Scope::new(&params);
                    s.unset = own.into_iter().filter(|n| !s.sees(n)).map(|n| (n, line)).collect();
                    let body = s.block(body, &HashSet::new())?;
                    self.used.extend(free.into_iter().map(|x| (x, line)));
                    Sk::Fn { name: n, method, params, body }
                }
                k => k,
            };
            out.push(St { k, line });
        }
        Ok(out)
    }
}
