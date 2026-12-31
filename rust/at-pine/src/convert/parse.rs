//! Tokens → tree. `x = if/switch/for …` stays in place (Ex::Block); lower works out what it means.
use super::lex::{Tok, T};
use super::Fail;

#[derive(Clone, Debug)]
pub struct X { pub e: Ex, pub line: u32 }
#[derive(Clone, Debug)]
pub enum Ex {
    Num(f64, bool), Str(String), Color, Name(String), Attr(Box<X>, String), Index(Box<X>, Box<X>),
    Call(Box<X>, Vec<Tr>, Vec<(Option<String>, X)>), Bin(&'static str, Box<X>, Box<X>), Un(&'static str, Box<X>), Tern(Box<X>, Box<X>, Box<X>), Tuple(Vec<X>), Block(Box<St>),
}
/// The name of a type and the types in its angle brackets.
#[derive(Clone, Debug, PartialEq)]
pub struct Tr { pub name: String, pub args: Vec<Tr> }
#[derive(Clone, Debug)]
pub struct Param { pub name: String, pub ty: Option<Tr>, pub def: Option<X> }
#[derive(Clone, Debug)]
pub struct St { pub k: Sk, pub line: u32 }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode { Plain, Var, Varip }
#[derive(Clone, Debug)]
pub enum Sk {
    Decl { mode: Mode, ty: Option<Tr>, name: String, val: X }, Tuple { names: Vec<String>, val: X }, Assign { to: X, op: &'static str, val: X },
    If { c: X, a: Vec<St>, b: Vec<St> }, Switch { on: Option<X>, arms: Vec<(Option<X>, Vec<St>)> }, For { var: String, from: X, to: X, by: Option<X>, body: Vec<St> },
    ForIn { names: Vec<String>, over: X, body: Vec<St> }, While { c: X, body: Vec<St> }, Break, Continue, Expr(X),
    Fn { name: String, method: bool, params: Vec<Param>, body: Vec<St> }, Type { name: String, fields: Vec<Param> }, Enum { name: String, fields: Vec<String> }, Import(String),
}

type R<A> = Result<A, Fail>;
pub struct P { t: Vec<Tok>, i: usize }
const QUAL: [&str; 4] = ["series", "simple", "const", "input"];

pub fn parse(t: Vec<Tok>) -> R<Vec<St>> {
    let mut p = P { t, i: 0 };
    let mut out = vec![];
    while p.cur() != &T::End { p.line_into(&mut out)? }
    Ok(out)
}
impl P {
    fn at(&self, k: usize) -> &T { self.t.get(self.i + k).map_or(&T::End, |t| &t.t) }
    fn cur(&self) -> &T { self.at(0) }
    fn line(&self) -> u32 { self.t[self.i.min(self.t.len() - 1)].line }
    fn fail<A>(&self, why: impl Into<String>) -> R<A> { Err(Fail::new(self.line(), why)) }
    fn is(&self, o: &str) -> bool { matches!(self.cur(), T::Op(x) if *x == o) }
    fn op_at(&self, k: usize, o: &str) -> bool { matches!(self.at(k), T::Op(x) if *x == o) }
    fn eat(&mut self, o: &str) -> bool { let y = self.is(o); self.i += usize::from(y); y }
    fn need(&mut self, o: &str) -> R<()> { if self.eat(o) { Ok(()) } else { let c = format!("{o:?} expected, found {:?}", self.cur()); self.fail(format!("syntax: {c}")) } }
    fn word(&self, w: &str) -> bool { matches!(self.cur(), T::Name(x) if x == w) }
    fn eat_word(&mut self, w: &str) -> bool { let y = self.word(w); self.i += usize::from(y); y }
    fn name(&mut self) -> R<String> { if let T::Name(n) = self.cur() { let n = n.clone(); self.i += 1; Ok(n) } else { let c = format!("a name expected, found {:?}", self.cur()); self.fail(format!("syntax: {c}")) } }

    /// Reads one line (several statements joined by commas) and adds it.
    fn line_into(&mut self, out: &mut Vec<St>) -> R<()> {
        if self.cur() == &T::Nl { self.i += 1; return Ok(()) }
        loop {
            let s = self.stmt()?;
            let block = matches!(self.t[self.i - 1].t, T::Out);      // a statement that ended in a block has eaten the end of the line
            out.push(s);
            if block { return Ok(()) }
            if self.eat(",") && self.cur() != &T::Nl { continue }      // a comma left at the end of a line is dropped
            return match self.cur() { T::Nl => { self.i += 1; Ok(()) } T::End | T::Out => Ok(()), c => { let c = format!("syntax: {c:?} in the middle of a line"); self.fail(c) } };
        }
    }
    /// The indented block after the end of a line. Takes statements on the same line as well (after `=>`).
    fn block(&mut self) -> R<Vec<St>> {
        let mut out = vec![];
        if self.cur() != &T::Nl {
            loop { out.push(self.stmt()?); if !self.eat(",") || self.cur() == &T::Nl { return Ok(out) } }
        }
        self.i += 1;
        if self.cur() != &T::In { return self.fail("syntax: an indented block is needed") }
        self.i += 1;
        while self.cur() != &T::Out { if self.cur() == &T::End { return self.fail("syntax: the block does not end") } self.line_into(&mut out)? }
        self.i += 1;
        Ok(out)
    }
    /// If the name of a type begins here: (type, next place).
    fn type_at(&self, mut k: usize) -> Option<(Tr, usize)> {
        while matches!(self.at(k), T::Name(x) if QUAL.contains(&x.as_str())) && matches!(self.at(k + 1), T::Name(_)) { k += 1 }
        let T::Name(n) = self.at(k) else { return None };
        let mut t = Tr { name: n.clone(), args: vec![] };
        k += 1;
        if self.op_at(k, ".") { let T::Name(m) = self.at(k + 1) else { return None }; t.name = format!("{}.{m}", t.name); k += 2 }
        if self.op_at(k, "<") {
            loop { let (a, n) = self.type_at(k + 1)?; t.args.push(a); k = n; if !self.op_at(k, ",") { break } }
            if !self.op_at(k, ">") { return None }
            k += 1;
        }
        while self.op_at(k, "[") && self.op_at(k + 1, "]") { t = Tr { name: "array".into(), args: vec![t] }; k += 2 }
        Some((t, k))
    }
    /// Is this `name(…) =>`.
    fn is_fn(&self) -> bool {
        if !(matches!(self.cur(), T::Name(_)) && self.op_at(1, "(")) { return false }
        let (mut k, mut d) = (1, 0);
        loop {
            match self.at(k) { T::Op("(" | "[") => d += 1, T::Op(")" | "]") => d -= 1, T::End => return false, _ => {} }
            k += 1;
            if d == 0 { return self.op_at(k, "=>") }
        }
    }
    fn stmt(&mut self) -> R<St> {
        let line = self.line();
        let ok = |k| Ok(St { k, line });
        if let T::Name(w) = self.cur() {
            let next_name = matches!(self.at(1), T::Name(_));
            match w.as_str() {
                "if" | "for" | "while" | "switch" if !self.op_at(1, "=") => return self.control(),
                "break" => { self.i += 1; return ok(Sk::Break) }
                "continue" => { self.i += 1; return ok(Sk::Continue) }
                "import" if next_name => { let mut s = String::new(); while !matches!(self.cur(), T::Nl | T::End) { s += &match self.cur() { T::Name(n) if n == "import" => String::new(), T::Name(n) if n == "as" => " as ".into(), T::Name(n) => n.clone(), T::Op(o) => o.to_string(), T::Num(v, _) => v.to_string(), _ => " ".into() }; self.i += 1 } return ok(Sk::Import(s)) }
                "export" if next_name => { self.i += 1; return self.stmt() }
                "type" | "enum" if next_name && matches!(self.at(2), T::Nl) => return self.typedef(),
                "method" if next_name => { self.i += 1; return self.func(true) }
                _ => {}
            }
            if self.is_fn() { return self.func(false) }
        }
        let mode = if self.word("var") && !self.op_at(1, "=") { self.i += 1; Mode::Var } else if self.word("varip") && !self.op_at(1, "=") { self.i += 1; Mode::Varip } else { Mode::Plain };
        if let Some((ty, k)) = self.type_at(0) {
            if matches!(self.at(k), T::Name(_)) && self.op_at(k + 1, "=") {
                self.i += k;
                let name = self.name()?;
                self.i += 1;
                return ok(Sk::Decl { mode, ty: Some(ty), name, val: self.value()? });
            }
        }
        if matches!(self.cur(), T::Name(_)) && self.op_at(1, "=") { let name = self.name()?; self.i += 1; return ok(Sk::Decl { mode, ty: None, name, val: self.value()? }) }
        if mode != Mode::Plain { return self.fail("syntax: no declaration after var") }
        if self.is("[") {
            let (mut k, mut names) = (1, vec![]);
            while let T::Name(n) = self.at(k) { names.push(n.clone()); k += 1; if self.op_at(k, ",") { k += 1 } }
            if self.op_at(k, "]") && self.op_at(k + 1, "=") { self.i += k + 2; return ok(Sk::Tuple { names, val: self.value()? }) }
        }
        let e = self.expr()?;
        for op in [":=", "+=", "-=", "*=", "/=", "%="] { if self.eat(op) { return ok(Sk::Assign { to: e, op, val: self.value()? }) } }
        ok(Sk::Expr(e))
    }
    /// Right side of an assignment — an expression or an if, switch, for or while structure.
    fn value(&mut self) -> R<X> {
        if let T::Name(w) = self.cur() { if ["if", "for", "while", "switch"].contains(&w.as_str()) { let line = self.line(); return Ok(X { e: Ex::Block(Box::new(self.control()?)), line }) } }
        self.expr()
    }
    fn control(&mut self) -> R<St> {
        let line = self.line();
        let k = match self.name()?.as_str() {
            "if" => {
                let (c, a) = (self.expr()?, self.block()?);
                let b = if self.eat_word("else") { if self.word("if") { vec![self.control()?] } else { self.block()? } } else { vec![] };
                Sk::If { c, a, b }
            }
            "while" => Sk::While { c: self.expr()?, body: self.block()? },
            "for" => {
                if self.is("[") || matches!(self.at(1), T::Name(n) if n == "in") {
                    let mut names = vec![];
                    if self.eat("[") { loop { names.push(self.name()?); if !self.eat(",") { break } } self.need("]")? } else { names.push(self.name()?) }
                    if !self.eat_word("in") { return self.fail("syntax: for … in") }
                    Sk::ForIn { names, over: self.expr()?, body: self.block()? }
                } else {
                    let var = self.name()?;
                    self.need("=")?;
                    let from = self.expr()?;
                    if !self.eat_word("to") { return self.fail("syntax: for … to") }
                    let to = self.expr()?;
                    let by = if self.eat_word("by") { Some(self.expr()?) } else { None };
                    Sk::For { var, from, to, by, body: self.block()? }
                }
            }
            _ => {
                let on = if self.cur() == &T::Nl { None } else { Some(self.expr()?) };
                self.i += 1;
                if self.cur() != &T::In { return self.fail("syntax: switch without a branch") }
                self.i += 1;
                let mut arms = vec![];
                while self.cur() != &T::Out {
                    let c = if self.is("=>") { None } else { Some(self.expr()?) };
                    self.need("=>")?;
                    let b = self.block()?;
                    if self.cur() == &T::Nl { self.i += 1 }
                    arms.push((c, b));
                }
                self.i += 1;
                Sk::Switch { on, arms }
            }
        };
        // when a one-line block left the end of the line behind, it is brought to the same shape as the end of a block
        Ok(St { k, line })
    }
    fn func(&mut self, method: bool) -> R<St> {
        let line = self.line();
        let name = self.name()?;
        self.need("(")?;
        let mut params = vec![];
        while !self.eat(")") {
            let ty = match self.type_at(0) { Some((t, k)) if matches!(self.at(k), T::Name(_)) => { self.i += k; Some(t) } _ => { while matches!(self.cur(), T::Name(x) if QUAL.contains(&x.as_str())) && matches!(self.at(1), T::Name(_)) { self.i += 1 } None } };
            let name = self.name()?;
            let def = if self.eat("=") { Some(self.expr()?) } else { None };
            params.push(Param { name, ty, def });
            if !self.eat(",") && !self.is(")") { return self.fail("syntax: function parameters") }
        }
        self.need("=>")?;
        Ok(St { k: Sk::Fn { name, method, params, body: self.block()? }, line })
    }
    fn typedef(&mut self) -> R<St> {
        let line = self.line();
        let is_enum = self.word("enum");
        self.i += 1;
        let name = self.name()?;
        if self.cur() != &T::Nl || self.at(1) != &T::In { return self.fail("syntax: type definition") }
        self.i += 2;
        let (mut fields, mut items) = (vec![], vec![]);
        while self.cur() != &T::Out {
            if is_enum { items.push(self.name()?); if self.eat("=") { self.expr()?; } }
            else {
                self.eat_word("varip");
                let Some((ty, k)) = self.type_at(0) else { return self.fail("syntax: type of a field") };
                self.i += k;
                let name = self.name()?;
                let def = if self.eat("=") { Some(self.expr()?) } else { None };
                fields.push(Param { name, ty: Some(ty), def });
            }
            if self.cur() == &T::Nl { self.i += 1 } else { return self.fail("syntax: after a field") }
        }
        self.i += 1;
        Ok(St { k: if is_enum { Sk::Enum { name, fields: items } } else { Sk::Type { name, fields } }, line })
    }

    pub fn expr(&mut self) -> R<X> {
        let line = self.line();
        let c = self.bin(0)?;
        if !self.eat("?") { return Ok(c) }
        let a = self.expr()?;
        self.need(":")?;
        let b = self.expr()?;
        Ok(X { e: Ex::Tern(Box::new(c), Box::new(a), Box::new(b)), line })
    }
    fn bin(&mut self, lv: usize) -> R<X> {
        const LV: [&[&str]; 6] = [&["or"], &["and"], &["==", "!="], &["<=", ">=", "<", ">"], &["+", "-"], &["*", "/", "%"]];
        if lv == LV.len() { return self.unary() }
        let line = self.line();
        let mut l = self.bin(lv + 1)?;
        'more: loop {
            for o in LV[lv] {
                if if lv < 2 { self.eat_word(o) } else { self.eat(o) } { let r = self.bin(lv + 1)?; l = X { e: Ex::Bin(o, Box::new(l), Box::new(r)), line }; continue 'more }
            }
            return Ok(l);
        }
    }
    fn unary(&mut self) -> R<X> {
        let line = self.line();
        for o in ["-", "+"] { if self.eat(o) { return Ok(X { e: Ex::Un(o, Box::new(self.unary()?)), line }) } }
        if self.eat_word("not") { return Ok(X { e: Ex::Un("not", Box::new(self.unary()?)), line }) }
        self.postfix()
    }
    fn postfix(&mut self) -> R<X> {
        let line = self.line();
        let mut e = match self.cur().clone() {
            T::Num(v, i) => { self.i += 1; Ex::Num(v, i) }
            T::Str(s) => { self.i += 1; Ex::Str(s) }
            T::Color => { self.i += 1; Ex::Color }
            T::Name(n) => { self.i += 1; Ex::Name(n) }
            T::Op("(") => { self.i += 1; let e = self.expr()?; self.need(")")?; e.e }
            T::Op("[") => { self.i += 1; let mut v = vec![]; while !self.eat("]") { v.push(self.expr()?); if !self.eat(",") && !self.is("]") { return self.fail("syntax: tuple") } } Ex::Tuple(v) }
            c => return self.fail(format!("syntax: an expression expected, found {c:?}")),
        };
        loop {
            let x = |e| Box::new(X { e, line });
            if self.eat(".") { let n = self.name()?; e = Ex::Attr(x(e), n); continue }
            if self.is("[") { self.i += 1; let k = self.expr()?; self.need("]")?; e = Ex::Index(x(e), Box::new(k)); continue }
            // type arguments in angle brackets: only for name<type>(
            let mut generic = vec![];
            if self.is("<") && matches!(e, Ex::Attr(..)) {
                let (mut k, mut ok) = (0, true);
                loop { match self.type_at(k + 1) { Some((t, n)) => { generic.push(t); k = n } None => { ok = false; break } } if !self.op_at(k, ",") { break } }
                if ok && self.op_at(k, ">") && self.op_at(k + 1, "(") { self.i += k + 1 } else { generic.clear() }
            }
            if !self.is("(") { return Ok(X { e, line }) }
            self.i += 1;
            let mut args = vec![];
            while !self.eat(")") {
                let kw = if matches!(self.cur(), T::Name(_)) && self.op_at(1, "=") { let n = self.name()?; self.i += 1; Some(n) } else { None };
                args.push((kw, self.expr()?));
                if !self.eat(",") && !self.is(")") { let c = format!("syntax: {:?} after an argument", self.cur()); return self.fail(c) }
            }
            e = Ex::Call(x(e), generic, args);
        }
    }
}
