//! Tree → typed statements. For each expression it collects the Rust text together with the variables read, the past, the functions called and what is changed, so that emit picks only what reaches a decision.
//! An unknown name is refused right here. What is known but cannot be converted is marked in bad, and becomes a refusal only when it reaches a decision.
use super::parse::{Ex, Mode, Param, Sk, St, Tr, X};
use super::{table, Fail};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

type R<A> = Result<A, Fail>;
const NO_BOOL_NA: &str = "a bool of v6 has no na";
#[derive(Clone, Debug, PartialEq)]
pub enum Ty { Na, Bool, Int, Float, Str, Enum(String), Arr(Box<Ty>), Map(Box<Ty>, Box<Ty>), Obj(usize), Tup(Vec<Ty>), Void, /** a drawing, or something not converted — the reason is in bad */ No }
use Ty::*;
impl Ty {
    pub fn num(&self) -> bool { matches!(self, Int | Float | Na) }
    fn shared(&self) -> bool { matches!(self, Arr(_) | Map(..) | Obj(_)) }
    fn has_no(&self) -> bool { match self { No => true, Arr(a) => a.has_no(), Map(k, a) => k.has_no() || a.has_no(), Tup(v) => v.iter().any(Ty::has_no), _ => false } }
}
/// What an expression or statement depends on.
#[derive(Clone, Debug, Default)]
pub struct Deps { pub reads: Vec<usize>, pub hist: Vec<usize>, pub calls: Vec<usize>, pub secs: Vec<usize>, pub writes: Vec<usize>, pub muts: Vec<usize>, pub state: Vec<(String, String)>, pub bad: Option<Fail> }
impl Deps {
    fn add(&mut self, o: &Deps) {
        self.reads.extend(&o.reads); self.hist.extend(&o.hist); self.calls.extend(&o.calls); self.secs.extend(&o.secs); self.writes.extend(&o.writes); self.muts.extend(&o.muts);
        self.state.extend(o.state.iter().cloned());
        if self.bad.is_none() { self.bad.clone_from(&o.bad) }
    }
}
#[derive(Clone, Debug)]
pub struct Exp { pub ty: Ty, pub code: String, pub d: Deps, /** variables that share the array or map */ pub refs: Vec<usize>, pub konst: bool, slice: bool }
/// The place in the code where a function call or a new object goes (emit fills in only the arguments needed).
pub fn hole(k: usize) -> String { format!("\u{1}{k}\u{2}") }

pub struct Var { pub name: String, pub ty: Ty, pub place: String, pub h: String, pub root: usize, pub konst: Option<Exp>, in_loop: bool, pub why: Option<Fail>, pub owner: usize, /** for an argument or field, what it belongs to */ pub param: Option<usize>, pub field: bool, /** declared with var */ kept: bool }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum First { No, Let, Keep }
#[derive(Debug)]
pub enum Kind { Set(usize, Exp, First), Pull(Vec<Option<usize>>, Exp, bool), Do(Exp), If(Exp, Vec<Stm>, Vec<Stm>), For(usize, Exp, Exp, Exp, Vec<Stm>), In(Vec<usize>, Exp, Vec<Stm>), While(Exp, Vec<Stm>), Break, Continue, Plot(usize, Exp), Sec(Exp) }
#[derive(Debug)]
pub struct Stm { pub id: usize, pub k: Kind }
#[derive(Clone, Debug, Default)]
pub struct Info { pub line: u32, pub d: Deps, pub writes: Vec<usize>, pub parent: Option<usize>, pub owner: usize, pub of_loop: Option<usize> }
/// One version of a function (per argument types) or a user type. 0 = the body.
pub struct Fun { pub name: String, pub obj: bool, pub params: Vec<usize>, pub body: Vec<Stm>, pub ret: Option<usize>, key: Vec<Ty>, stateful: bool, /** looks at the past of an outer var */ pub looks: bool }
pub struct Call { pub fun: usize, pub args: Vec<Option<Exp>>, pub stm: usize, pub used: bool, pub within: Option<(usize, usize)>, pub lost: bool, /** a call written in a branch of ?: or and */ pub lazy: bool, /** a call at a place the function always passes */ pub plain: bool }
pub struct Input { pub name: String, pub ty: &'static str, pub def: String }
pub struct Low {
    pub version: u32, pub strategy: bool, pub conf: Vec<(String, String)>, pub vars: Vec<Var>, pub infos: Vec<Info>, pub funs: Vec<Fun>, pub calls: Vec<Call>, pub inputs: Vec<Input>,
    pub plots: Vec<(String, usize)>, pub secs: Vec<(usize, Ty)>, pub muts: Vec<(usize, usize)>, pub drops: Vec<(String, u32)>, pub notes: Vec<String>, /** conditions that are counted: line, the name they are kept in, text */ pub watch: Option<Vec<(u32, String, String)>>,
    defs: HashMap<String, Vec<(usize, Vec<Param>, Vec<St>, bool)>>, enums: HashMap<String, Vec<String>>, types: HashMap<String, usize>, fields: Vec<Vec<Param>>,
    scopes: Vec<HashMap<String, usize>>, outs: Vec<Vec<Stm>>, parents: Vec<usize>, loops: Vec<usize>, cur: usize, owner: usize, n: usize, assigned: HashSet<String>, heavy: HashSet<String>, hint: Option<String>, line: u32, base_loop: usize, depth0: usize, lazy: bool, series: HashMap<String, usize>, busy: Vec<usize>, declared: bool,
}
pub const BK: usize = 0;

struct Sig { params: Vec<(String, char, Option<String>)>, ret: String, code: String }
type Sigs = HashMap<&'static str, Vec<Sig>>;
fn sigs(t: &'static str, orders: bool) -> Sigs {
    let mut m: Sigs = HashMap::new();
    for l in t.lines().filter(|l| !l.is_empty()) {
        let v: Vec<&str> = l.splitn(if orders { 3 } else { 4 }, '|').collect();
        let params = v[1].split(' ').filter(|p| !p.is_empty()).map(|p| {
            let (p, d) = p.split_once('=').map_or((p, None), |(p, d)| (p, Some(d.to_string())));
            let (n, t) = p.split_once(':').unwrap_or((p, "f"));
            (n.to_string(), t.chars().next().unwrap_or('f'), d)
        }).collect();
        m.entry(v[0]).or_default().push(if orders { Sig { params, ret: "o".into(), code: format!("g.bk.{}", v[2]) } } else { Sig { params, ret: v[2].into(), code: v[3].into() } });
    }
    m
}
static FNS: LazyLock<Sigs> = LazyLock::new(|| sigs(table::FNS, false));
static ORDERS: LazyLock<Sigs> = LazyLock::new(|| sigs(table::ORDERS, true));
static VARS: LazyLock<HashMap<&'static str, (char, &'static str, &'static str)>> = LazyLock::new(|| table::VARS.lines().filter(|l| !l.is_empty()).map(|l| { let (n, r) = l.split_once('=').expect("table"); let mut v = r.splitn(3, '|'); let mut x = || v.next().expect("table"); (n, (x().chars().next().expect("table"), x(), x())) }).collect());
const DRAWN: &str = "the value of a dropped drawing, color or alert is used in the decision";
const STRATEGY: [&str; 33] = ["title", "shorttitle", "overlay", "format", "precision", "scale", "pyramiding", "calc_on_order_fills", "calc_on_every_tick", "max_bars_back", "backtest_fill_limits_assumption", "default_qty_type", "default_qty_value", "initial_capital", "currency", "slippage", "commission_type", "commission_value", "process_orders_on_close", "close_entries_rule", "margin_long", "margin_short", "explicit_plot_zorder", "max_lines_count", "max_labels_count", "max_boxes_count", "calc_bars_count", "risk_free_rate", "use_bar_magnifier", "fill_orders_on_standard_ohlc", "max_polylines_count", "dynamic_requests", "behind_chart"];

// ── Walking the tree ──
pub fn each<'a>(b: &'a [St], f: &mut dyn FnMut(&'a X), s: &mut dyn FnMut(&'a St)) {
    for t in b {
        s(t);
        let mut x = |e: &'a X, s: &mut dyn FnMut(&'a St)| inside(e, f, s);
        match &t.k {
            Sk::Decl { val, .. } | Sk::Tuple { val, .. } => x(val, s),
            Sk::Assign { to, val, .. } => { x(to, s); x(val, s) }
            Sk::If { c, a, b } => { x(c, s); each(a, f, s); each(b, f, s) }
            Sk::Switch { on, arms } => { if let Some(o) = on { x(o, s) } for (c, b) in arms { if let Some(c) = c { inside(c, f, s) } each(b, f, s) } }
            Sk::For { from, to, by, body, .. } => { x(from, s); x(to, s); if let Some(b) = by { x(b, s) } each(body, f, s) }
            Sk::ForIn { over, body, .. } => { x(over, s); each(body, f, s) }
            Sk::While { c, body } => { x(c, s); each(body, f, s) }
            Sk::Expr(e) => x(e, s),
            Sk::Fn { body, .. } => each(body, f, s),
            _ => {}
        }
    }
}
fn inside<'a>(e: &'a X, f: &mut dyn FnMut(&'a X), s: &mut dyn FnMut(&'a St)) {
    f(e);
    match &e.e {
        Ex::Attr(a, _) | Ex::Un(_, a) => inside(a, f, s),
        Ex::Index(a, b) | Ex::Bin(_, a, b) => { inside(a, f, s); inside(b, f, s) }
        Ex::Call(c, _, v) => { inside(c, f, s); for a in v { inside(&a.1, f, s) } }
        Ex::Tern(a, b, c) => { inside(a, f, s); inside(b, f, s); inside(c, f, s) }
        Ex::Tuple(v) => for a in v { inside(a, f, s) },
        Ex::Block(b) => each(std::slice::from_ref(b), f, s),
        _ => {}
    }
}
/// a.b.c → "a.b.c".
fn dotted(e: &X) -> Option<String> { match &e.e { Ex::Name(n) => Some(n.clone()), Ex::Attr(a, n) => Some(format!("{}.{n}", dotted(a)?)), _ => None } }
fn root(e: &X) -> Option<&str> { match &e.e { Ex::Name(n) => Some(n), Ex::Attr(a, _) => root(a), _ => None } }

/// An expression as it is written in the source, near enough to find it there.
fn say(x: &X) -> String {
    let all = |v: &[X]| v.iter().map(say).collect::<Vec<_>>().join(", ");
    let side = |x: &X| if matches!(x.e, Ex::Bin(..) | Ex::Tern(..)) { format!("({})", say(x)) } else { say(x) };
    match &x.e {
        Ex::Num(v, _) => v.to_string(),
        Ex::Str(s) => format!("{s:?}"),
        Ex::Name(n) => n.clone(),
        Ex::Attr(a, n) => format!("{}.{n}", say(a)),
        Ex::Index(a, k) => format!("{}[{}]", side(a), say(k)),
        Ex::Call(f, _, a) => format!("{}({})", say(f), a.iter().map(|(n, x)| n.as_ref().map_or(String::new(), |n| format!("{n}=")) + &say(x)).collect::<Vec<_>>().join(", ")),
        Ex::Bin(o, a, b) => {
            let rank = |o: &str| match o { "or" => 0, "and" => 1, "+" | "-" => 3, "*" | "/" | "%" => 4, _ => 2 };
            let part = |x: &X, least: i32| match &x.e { Ex::Bin(i, ..) if rank(i) < least => format!("({})", say(x)), Ex::Tern(..) => format!("({})", say(x)), _ => say(x) };
            format!("{} {o} {}", part(a, rank(o)), part(b, rank(o) + i32::from(rank(o) > 1)))
        }
        Ex::Un("not", a) => format!("not {}", side(a)),
        Ex::Un(o, a) => format!("{o}{}", side(a)),
        Ex::Tern(a, b, c) => format!("{} ? {} : {}", say(a), side(b), side(c)),
        Ex::Tuple(v) => format!("[{}]", all(v)),
        Ex::Color | Ex::Block(_) => "…".into(),
    }
}

/// watch: the code counts how often each condition was asked and was true (M110.2). Without it the code is what it always was.
pub fn lower(tree: Vec<St>, version: u32, watch: bool) -> R<Low> {
    let mut l = Low { version, strategy: false, conf: vec![], vars: vec![], infos: vec![], funs: vec![Fun { name: "main".into(), obj: false, params: vec![], body: vec![], ret: None, key: vec![], stateful: true, looks: false }], calls: vec![], inputs: vec![], plots: vec![], secs: vec![], muts: vec![], drops: vec![], notes: vec![], watch: watch.then(Vec::new),
        defs: HashMap::new(), enums: HashMap::new(), types: HashMap::new(), fields: vec![vec![]], scopes: vec![HashMap::new()], outs: vec![vec![]], parents: vec![], loops: vec![], cur: 0, owner: 0, n: 0, lazy: false, assigned: HashSet::new(), heavy: HashSet::new(), hint: None, line: 0, base_loop: 0, depth0: 1, series: HashMap::new(), busy: vec![], declared: false };
    l.var("broker", Void, 0);
    each(&tree, &mut |_| {}, &mut |s| if let Sk::Assign { to, .. } = &s.k { if let Ex::Name(n) = &to.e { l.assigned.insert(n.clone()); } });
    // a function with request.security in it is written out at the place of the call
    loop {
        let mut more = vec![];
        for s in &tree {
            let Sk::Fn { name, body, .. } = &s.k else { continue };
            let mut hit = false;
            each(body, &mut |e| if let Ex::Call(c, ..) = &e.e { if let Some(n) = dotted(c) { hit |= n == "request.security" || l.heavy.contains(&n) || n.rsplit('.').next().is_some_and(|m| n.contains('.') && l.heavy.contains(m)) } }, &mut |_| {});
            if hit && !l.heavy.contains(name) { more.push(name.clone()) }
        }
        if more.is_empty() { break }
        l.heavy.extend(more);
    }
    for s in tree {
        l.line = s.line;
        match s.k {
            Sk::Fn { name, method, params, body } => { let k = l.busy.len() + l.defs.values().map(Vec::len).sum::<usize>(); l.defs.entry(name).or_default().push((k, params, body, method)) }
            Sk::Import(s2) => return Err(Fail::new(s.line, format!("import — somebody else's library: {s2}"))),
            Sk::Enum { name, fields } => { l.enums.insert(name, fields); }
            Sk::Type { name, fields } => {
                let k = l.funs.len();
                l.funs.push(Fun { name: name.clone(), obj: true, params: vec![], body: vec![], ret: None, key: vec![], stateful: false, looks: false });
                l.fields.push(vec![]);
                l.types.insert(name, k);
                for f in &fields { let ty = l.ty(f.ty.as_ref().expect("a field has a type"))?; let v = l.var(&f.name, ty, k); (l.vars[v].param, l.vars[v].field) = (Some(k), true); l.funs[k].params.push(v) }
                l.fields[k] = fields;
            }
            _ => l.stmt(&s)?,
        }
    }
    if !l.declared { return Err(Fail::new(1, "no indicator() or strategy() (libraries are not converted)")) }
    // an unknown name inside a function that is never called is refused too
    for (name, v) in l.defs.clone() { for (k, params, body, _) in v { if l.funs.iter().all(|f| f.name != format!("{name}_{k}")) && !l.heavy.contains(&name) { l.names(&name, &params, &body)? } } }
    let b = l.outs.pop().expect("body");
    l.funs[0].body.extend(b);
    Ok(l)
}

/// The Rust spelling ({:?}) of a text constant → the original text.
fn text(code: &str) -> String {
    let (mut out, mut c) = (String::new(), code.trim_start_matches('"').strip_suffix('"').unwrap_or(code).chars());
    while let Some(x) = c.next() {
        if x != '\\' { out.push(x); continue }
        match c.next() { Some('n') => out.push('\n'), Some('t') => out.push('\t'), Some('r') => out.push('\r'), Some('0') => out.push('\0'), Some('u') => { let h: String = c.by_ref().skip(1).take_while(|x| *x != '}').collect(); out.extend(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32)) } Some(x) => out.push(x), None => {} }
    }
    out
}
/// When finding how many bars to look back calls a function, it is found first (so that g is not borrowed twice).
fn early(k: &str, f: impl Fn(&str) -> String) -> String { if k.contains('\u{1}') || k.contains("self.") { format!("{{ let k_ = {k}; {} }}", f("k_")) } else { f(k) } }

impl Low {
    // ── Names and variables ──
    fn id(&mut self) -> usize { self.n += 1; self.n }
    fn var(&mut self, name: &str, ty: Ty, owner: usize) -> usize {
        let k = self.vars.len();
        self.vars.push(Var { name: name.into(), ty, place: format!("{name}_{k}"), h: String::new(), root: k, konst: None, in_loop: self.loops.len() > self.base_loop, why: None, owner, param: None, field: false, kept: false });
        k
    }
    /// Declares a name at the present place.
    fn declare(&mut self, name: &str, ty: Ty, first: First) -> usize {
        let top = self.owner == 0 && self.outs.len() == self.depth0;
        let k = self.var(name, ty, self.owner);
        let v = &mut self.vars[k];
        v.kept = first == First::Keep;
        let n = format!("{name}_{k}");
        (v.place, v.h) = if top { (format!("g.{n}"), format!("g.h_{n}")) } else { (if first == First::Keep { format!("self.{n}") } else { n.clone() }, format!("self.h_{n}")) };
        self.scopes.last_mut().expect("scope").insert(name.into(), k);
        k
    }
    fn find(&self, n: &str) -> Option<usize> { self.scopes.iter().rev().find_map(|s| s.get(n).copied()) }
    pub fn group(&self, mut v: usize) -> usize { while self.vars[v].root != v { v = self.vars[v].root } v }
    fn join(&mut self, a: usize, b: usize) { let (a, b) = (self.group(a), self.group(b)); self.vars[a].root = b }
    fn ty(&self, t: &Tr) -> R<Ty> {
        Ok(match t.name.as_str() {
            "int" => Int, "float" => Float, "bool" => Bool, "string" => Str,
            "array" => Arr(Box::new(match t.args.first() { Some(a) => self.ty(a)?, None => Float })),
            "map" => match &t.args[..] { [k, a] => Map(Box::new(self.ty(k)?), Box::new(self.ty(a)?)), _ => return Err(Fail::new(self.line, "type of map")) },
            "matrix" | "color" | "line" | "label" | "box" | "table" | "linefill" | "polyline" | "chart.point" | "hline" | "plot" | "footprint" | "volume_row" => No,
            n if self.types.contains_key(n) => Obj(self.types[n]),
            n if self.enums.contains_key(n) => Enum(n.into()),
            n => return Err(Fail::new(self.line, format!("unknown type {n}"))),
        })
    }

    // ── Making expressions ──
    fn e(&self, ty: Ty, code: impl Into<String>) -> Exp { Exp { ty, code: code.into(), d: Deps::default(), refs: vec![], konst: false, slice: false } }
    fn k(&self, ty: Ty, code: impl Into<String>) -> Exp { Exp { konst: true, ..self.e(ty, code) } }
    fn bad(&self, why: impl Into<String>) -> Exp { let mut e = self.e(No, "()"); e.d.bad = Some(Fail::new(self.line, why)); e }
    fn mark(&self, mut e: Exp, why: impl Into<String>) -> Exp { if e.d.bad.is_none() { e.d.bad = Some(Fail::new(self.line, why)) } e }
    fn mix(&self, ty: Ty, code: String, of: &[&Exp]) -> Exp {
        let mut e = self.e(ty, code);
        for o in of { e.d.add(&o.d) }
        e.konst = of.iter().all(|o| o.konst) && !e.code.contains("g.") && !e.code.contains("self.");
        if e.ty == No && e.d.bad.is_none() { e.d.bad = Some(Fail::new(self.line, "the types do not fit")) }
        e
    }
    /// Something that could not be converted: notes that the effects of the arguments are lost.
    fn lose(&mut self, of: &[Exp], why: &str) -> Exp { for e in of { for c in e.d.calls.clone() { self.calls[c].lost = true } } let mut b = self.bad(why); for e in of { b.d.muts.extend(&e.d.muts); b.d.writes.extend(&e.d.writes) } b }
    fn cast(&self, e: Exp, to: &Ty) -> Exp {
        if e.ty == *to || e.ty == No { return e }
        match (&e.ty, to) {
            (_, No) => { let b = self.bad(DRAWN); Exp { d: { let mut d = e.d; if d.bad.is_none() { d.bad = b.d.bad } d }, ty: No, ..b } }
            (Na, _) => Exp { ty: to.clone(), code: "Na::na()".into(), ..e },
            (Int | Float, Int | Float) => Exp { ty: to.clone(), ..e },
            (Int | Float, Bool) if self.version < 6 => { let code = format!("truthy({})", e.code); Exp { ty: Bool, code, ..e } }
            (Arr(a), Arr(_)) if **a == Na => Exp { ty: to.clone(), ..e },
            (Arr(a), Arr(b)) if a.num() && b.num() => Exp { ty: to.clone(), ..e },
            (Tup(a), Tup(b)) if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a == b || *a == Na || a.num() && b.num()) => Exp { ty: to.clone(), ..e },
            _ => { let why = format!("the types do not fit: {:?} expected, found {:?}", to, e.ty); let e = self.mark(e, why); Exp { ty: No, ..e } }
        }
    }
    /// One type for two branches.
    fn both(a: &Ty, b: &Ty) -> Ty {
        match (a, b) {
            (Na, x) | (x, Na) => x.clone(), (No, _) | (_, No) => No, (Float, Int) | (Int, Float) => Float,
            (Tup(a), Tup(b)) if a.len() == b.len() => Tup(a.iter().zip(b).map(|(a, b)| Self::both(a, b)).collect()), _ => a.clone(),
        }
    }
    fn state(&mut self, e: &mut Exp, ty: &str) -> String {
        let n = format!("s{}", self.id());
        e.d.state.push((n.clone(), ty.into()));
        if self.loops.len() > self.base_loop && e.d.bad.is_none() { e.d.bad = Some(Fail::new(self.line, "a function that builds up history inside a loop")) }
        self.funs[self.owner].stateful = true;
        format!("self.{n}")
    }
    fn read(&mut self, v: usize) -> Exp {
        if let Some(k) = &self.vars[v].konst { return k.clone() }
        let x = &self.vars[v];
        let mut e = self.e(x.ty.clone(), if x.ty.shared() || matches!(x.ty, Tup(_)) { format!("{}.clone()", x.place) } else { x.place.clone() });
        e.d.reads.push(v);
        if x.ty.has_no() { e.d.bad.clone_from(&x.why); if e.d.bad.is_none() { e.d.bad = Some(Fail::new(self.line, DRAWN)) } }
        if matches!(x.ty, Arr(_) | Map(..)) { e.refs.push(v) }
        e
    }

    // ── Statements ──
    fn open(&mut self, line: u32) -> usize {
        self.line = line;
        self.infos.push(Info { line, parent: self.parents.last().copied(), owner: self.owner, ..Info::default() });
        self.cur = self.infos.len() - 1;
        self.cur
    }
    fn close(&mut self, id: usize, k: Kind) {
        let i = &mut self.infos[id];
        match &k {
            Kind::Set(v, e, _) => { i.d.add(&e.d); i.writes.push(*v) }
            Kind::Pull(v, e, _) => { i.d.add(&e.d); i.writes.extend(v.iter().flatten()) }
            Kind::Do(e) | Kind::If(e, ..) | Kind::While(e, _) | Kind::Plot(_, e) | Kind::Sec(e) => i.d.add(&e.d),
            Kind::For(v, a, b, c, _) => { for e in [a, b, c] { i.d.add(&e.d) } i.writes.push(*v) }
            Kind::In(v, e, _) => { i.d.add(&e.d); i.writes.extend(v) }
            Kind::Break | Kind::Continue => i.of_loop = self.loops.last().copied(),
        }
        for m in i.d.muts.clone() { self.muts.push((m, id)) }
        self.outs.last_mut().expect("slot").push(Stm { id, k });
    }
    /// One branch: lowers its statements in a new scope.
    fn block(&mut self, parent: usize, b: &[St], to: Option<usize>, pre: impl FnOnce(&mut Self) -> R<()>) -> R<Vec<Stm>> {
        self.parents.push(parent);
        self.scopes.push(HashMap::new());
        self.outs.push(vec![]);
        pre(self)?;
        self.body(b, to)?;
        self.scopes.pop();
        self.parents.pop();
        Ok(self.outs.pop().expect("slot"))
    }
    /// Puts the value of the last statement into `to`.
    fn body(&mut self, b: &[St], to: Option<usize>) -> R<()> {
        let Some((last, rest)) = b.split_last() else { return Ok(()) };
        for s in rest { self.stmt(s)? }
        let Some(t) = to else { return self.stmt(last) };
        match &last.k {
            Sk::Expr(x) => { let id = self.open(last.line); let e = self.expr(x)?; self.set(id, t, e, First::No) }
            Sk::Decl { name, .. } => { self.stmt(last)?; self.give(last.line, name, t) }
            Sk::Assign { to: X { e: Ex::Name(name), .. }, .. } => { self.stmt(last)?; self.give(last.line, name, t) }
            Sk::If { .. } | Sk::Switch { .. } | Sk::For { .. } | Sk::ForIn { .. } | Sk::While { .. } => return self.control(last, Some(t)),
            _ => return self.stmt(last),
        }
        Ok(())
    }
    fn give(&mut self, line: u32, name: &str, t: usize) { let id = self.open(line); let v = self.find(name).expect("just declared"); let e = self.read(v); self.set(id, t, e, First::No) }
    /// t ← e. If t has no type yet it gets one here.
    fn set(&mut self, id: usize, t: usize, mut e: Exp, first: First) {
        if e.ty == Void { let code = std::mem::take(&mut e.code); if self.vars[t].ty == Na { self.vars[t].ty = Void } return self.act(id, Exp { code, ..e }) }
        let now = self.vars[t].ty.clone();
        let ty = if now == Void { Void } else { Self::both(&now, &e.ty) };
        if ty == No && self.vars[t].why.is_none() { self.vars[t].why.clone_from(&e.d.bad) }
        if ty.has_no() && self.vars[t].why.is_none() { self.vars[t].why.clone_from(&e.d.bad) }
        if now == Na || matches!(now, Tup(_)) || ty == Float && now == Int || ty == No && self.vars[t].param.is_none() { self.vars[t].ty = ty.clone() }
        let e = if first == First::Let && e.ty == Na { e } else { self.cast(e, &ty) };
        for r in e.refs.clone() { self.join(r, t) }
        let e = if e.slice { self.mark(e, "the result of array.slice is kept in a variable (it shares its elements with the original)") } else { e };
        self.close(id, Kind::Set(t, e, first));
    }
    /// A statement whose value is not used.
    fn act(&mut self, id: usize, mut e: Exp) {
         if let Some(k) = e.code.strip_prefix('\u{1}').and_then(|c| c.strip_suffix('\u{2}')).and_then(|c| c.parse::<usize>().ok()) {
            self.calls[k].used = false;
            // a function that returns a drawing can still be converted for what it does inside — only the value it returns is dropped
            let f = &self.funs[self.calls[k].fun];
            if e.ty == No && !(f.stateful && self.loops.len() > self.base_loop) { e.d.bad = None }
        }
        self.close(id, Kind::Do(e));
    }
    fn stmt(&mut self, s: &St) -> R<()> {
        self.line = s.line;
        match &s.k {
            Sk::Decl { mode, ty, name, val } => {
                let ty = match ty { Some(t) => self.ty(t)?, None => Na };
                let first = if *mode == Mode::Plain { First::Let } else { First::Keep };
                if let Ex::Block(b) = &val.e {
                    if first == First::Keep { return Err(Fail::new(s.line, "the first value of a var is an if, switch or for")) }
                    let id = self.open(s.line);
                    // inside the branches this name cannot be seen yet
                    let t = self.declare(name, ty, First::Let);
                    let hid = self.scopes.last_mut().expect("scope").remove(name);
                    let e = self.k(Na, "Na::na()");
                    self.close(id, Kind::Set(t, e, First::Let));
                    self.control(b, Some(t))?;
                    self.scopes.last_mut().expect("scope").insert(name.clone(), hid.expect("just declared"));
                    return Ok(());
                }
                self.hint = Some(name.clone());
                let id = self.open(s.line);
                let e = if first == First::Let { self.cond(val, name)? } else { self.expr(val)? };
                self.hint = None;
                self.line = s.line;
                let e = if *mode == Mode::Varip { self.mark(e, "varip (a value that changes inside the bar)") } else { e };
                let e = if e.ty == Void { self.mark(Exp { ty: No, ..e }, "uses the value of a function that has none") } else { e };
                let e = if self.version >= 6 && ty == Bool && e.ty == Na { self.mark(e, NO_BOOL_NA) } else { e };
                let e = if ty == Na { e } else { let t = self.cast(e.clone(), &ty); if ty == No && e.ty == Na { self.bad(DRAWN) } else { t } };
                let t = self.declare(name, ty, first);
                if first == First::Let && e.konst && !e.ty.has_no() && e.ty != Na && !e.ty.shared() && !self.assigned.contains(name) && !matches!(e.ty, Tup(_)) { self.vars[t].konst = Some(e.clone()); self.vars[t].ty = e.ty.clone() }
                self.set(id, t, e, first);
            }
            Sk::Tuple { names, val } => {
                let id;
                let e = if let Ex::Block(b) = &val.e {
                    let i = self.open(s.line);
                    let t = self.declare("__t", Na, First::Let);
                    let e = self.k(Na, "Na::na()");
                    self.close(i, Kind::Set(t, e, First::Let));
                    self.control(b, Some(t))?;
                    id = self.open(s.line);
                    self.read(t)
                } else { id = self.open(s.line); self.expr(val)? };
                let tys: Vec<Ty> = match &e.ty { Tup(v) if v.len() >= names.len() => v.clone(), _ => vec![No; names.len()] };
                let e = if matches!(e.ty, Tup(_)) { e } else { self.mark(e, "[a, b] takes something that is not a tuple") };
                let mut vs = vec![];
                for (n, t) in names.iter().zip(tys) {
                    if n == "_" { vs.push(None); continue }
                    let v = self.declare(n, if t == Na { Float } else { t }, First::Let);
                    self.vars[v].why.clone_from(&e.d.bad);
                    for r in e.refs.clone() { if matches!(self.vars[v].ty, Arr(_) | Map(..)) { self.join(r, v) } }
                    vs.push(Some(v));
                }
                self.close(id, Kind::Pull(vs, e, true));
            }
            Sk::Assign { to, op, val } => {
                let bin = op.trim_end_matches('=');
                let val = if bin == ":" { val.clone() } else { X { e: Ex::Bin(["+", "-", "*", "/", "%"].into_iter().find(|o| *o == bin).expect("assignment sign"), Box::new(to.clone()), Box::new(val.clone())), line: s.line } };
                match &to.e {
                    Ex::Name(n) => {
                        let Some(v) = self.find(n) else { return Err(Fail::new(s.line, format!("undeclared name {n}"))) };
                        if let Ex::Block(b) = &val.e {
                            let id = self.open(s.line);
                            let t = self.declare("__t", Na, First::Let);
                            let e = self.k(Na, "Na::na()");
                            self.close(id, Kind::Set(t, e, First::Let));
                            self.control(b, Some(t))?;
                            let id = self.open(s.line);
                            let e = self.read(t);
                            self.set(id, v, e, First::No);
                            return Ok(());
                        }
                        let id = self.open(s.line);
                        let e = self.cond(&val, n)?;
                        let e = if self.vars[v].owner != self.owner { self.mark(e, "a function changes a variable outside it") } else { e };
                        let e = if self.version >= 6 && self.vars[v].ty == Bool && e.ty == Na { self.mark(e, NO_BOOL_NA) } else { e };
                        self.set(id, v, e, First::No);
                    }
                    Ex::Attr(o, f) => {
                        let id = self.open(s.line);
                        let e = self.expr(&val)?;
                        let o = self.expr(o)?;
                        let Obj(t) = o.ty else { let b = self.lose(&[e, o], DRAWN); self.act(id, Exp { ty: Void, ..b }); return Ok(()) };
                        let Some(fv) = self.field(t, f) else { return Err(Fail::new(s.line, format!("type {} has no field {f}", self.funs[t].name))) };
                        let ty = self.vars[fv].ty.clone();
                        if ty.has_no() { for c in e.d.calls { self.calls[c].lost = true } return Ok(()) }
                        let e = self.cast(e, &ty);
                        for r in e.refs.clone() { self.join(r, fv) }
                        let mut x = self.mix(Void, format!("{{ let x_ = {}; {}.set(|o_| o_.{} = x_) }}", e.code, bare(&o.code), safe(f)), &[&e, &o]);
                        x.d.writes.push(fv);
                        self.act(id, x);
                    }
                    _ => return Err(Fail::new(s.line, "assigns to something that is neither a variable nor a field")),
                }
            }
            Sk::If { .. } | Sk::Switch { .. } | Sk::For { .. } | Sk::ForIn { .. } | Sk::While { .. } => self.control(s, None)?,
            Sk::Break | Sk::Continue => { let id = self.open(s.line); self.close(id, if matches!(s.k, Sk::Break) { Kind::Break } else { Kind::Continue }) }
            Sk::Expr(x) => { let id = self.open(s.line); let e = self.expr(x)?; self.act(id, e) }
            Sk::Fn { .. } | Sk::Type { .. } | Sk::Enum { .. } | Sk::Import(_) => return Err(Fail::new(s.line, "a definition inside a block")),
        }
        Ok(())
    }
    fn control(&mut self, s: &St, to: Option<usize>) -> R<()> {
        self.line = s.line;
        match &s.k {
            Sk::If { c, a, b } => {
                let id = self.open(s.line);
                let c = self.cond(c, "")?;
                let c = self.cast(c, &Bool);
                let a = self.block(id, a, to, |_| Ok(()))?;
                let b = if let [St { k: Sk::If { .. }, .. }] = &b[..] { self.parents.push(id); self.scopes.push(HashMap::new()); self.outs.push(vec![]); self.control(&b[0], to)?; self.scopes.pop(); self.parents.pop(); self.outs.pop().expect("slot") } else { self.block(id, b, to, |_| Ok(()))? };
                self.close(id, Kind::If(c, a, b));
            }
            Sk::Switch { on, arms } => {
                let on = match on { Some(x) => { let id = self.open(s.line); let e = self.expr(x)?; let t = self.declare("__s", Na, First::Let); self.set(id, t, e, First::Let); Some(t) } None => None };
                self.arms(on, arms, to, s.line)?;
            }
            Sk::For { var, from, to: end, by, body } => {
                let id = self.open(s.line);
                let (a, b) = (self.expr(from)?, self.expr(end)?);
                let c = match by { Some(x) => self.expr(x)?, None => self.k(Int, "1.0") };
                let (a, b, c) = (self.cast(a, &Int), self.cast(b, &Int), self.cast(c, &Int));
                self.loops.push(id);
                let mut v = 0;
                let body = self.block(id, body, to, |l| { v = l.declare(var, Int, First::Let); l.vars[v].place = format!("{var}_{v}"); Ok(()) })?;
                self.loops.pop();
                self.close(id, Kind::For(v, a, b, c, body));
            }
            Sk::ForIn { names, over, body } => {
                let id = self.open(s.line);
                let e = self.expr(over)?;
                let tys = match (&e.ty, names.len()) { (Arr(a), 1) => vec![(**a).clone()], (Arr(a), 2) => vec![Int, (**a).clone()], (Map(k, a), 2) => vec![(**k).clone(), (**a).clone()], _ => vec![No; names.len()] };
                let e = if matches!(e.ty, Arr(_) | Map(..)) { e } else { self.mark(e, "for … in over something that is neither an array nor a map") };
                self.loops.push(id);
                let mut vs = vec![];
                let why = e.d.bad.clone();
                let body = self.block(id, body, to, |l| { for (n, t) in names.iter().zip(tys) { let v = l.declare(n, t, First::Let); l.vars[v].place = format!("{n}_{v}"); l.vars[v].why.clone_from(&why); vs.push(v) } Ok(()) })?;
                self.loops.pop();
                self.close(id, Kind::In(vs, e, body));
            }
            Sk::While { c, body } => {
                let id = self.open(s.line);
                self.loops.push(id);
                let c = self.expr(c)?;
                let c = self.cast(c, &Bool);
                let body = self.block(id, body, to, |_| Ok(()))?;
                self.loops.pop();
                self.close(id, Kind::While(c, body));
            }
            _ => return self.stmt(s),
        }
        Ok(())
    }
    fn arms(&mut self, on: Option<usize>, arms: &[(Option<X>, Vec<St>)], to: Option<usize>, line: u32) -> R<()> {
        let Some(((c, body), rest)) = arms.split_first() else { return Ok(()) };
        let id = self.open(line);
        let c = match c {
            None => self.k(Bool, "true"),
            Some(x) => { let e = self.expr(x)?; match on { Some(t) => { let o = self.read(t); self.binary("==", o, e) } None => e } }
        };
        let c = self.cast(c, &Bool);
        let a = self.block(id, body, to, |_| Ok(()))?;
        self.parents.push(id);
        self.scopes.push(HashMap::new());
        self.outs.push(vec![]);
        self.arms(on, rest, to, line)?;
        self.scopes.pop();
        self.parents.pop();
        let b = self.outs.pop().expect("slot");
        self.close(id, Kind::If(c, a, b));
        Ok(())
    }

    // ── Expressions ──
    fn expr(&mut self, x: &X) -> R<Exp> {
        let old = std::mem::replace(&mut self.line, x.line);
        let r = self.expr_(x);
        self.line = old;
        r
    }
    /// A condition: counted when watching, and where it compares with a value that is not there yet that is told apart. to = the name it is kept in.
    fn cond(&mut self, x: &X, to: &str) -> R<Exp> {
        // a bare name was counted where it got its value
        if self.watch.is_none() || !matches!(x.e, Ex::Bin(..) | Ex::Un(..) | Ex::Call(..)) { return self.expr(x) }
        let mut pair = None;
        let mut e = match &x.e {
            Ex::Bin(op, a, b) if matches!(*op, "<" | ">" | "<=" | ">=" | "==" | "!=") => {
                let (a, b) = (self.expr(a)?, self.expr(b)?);
                if a.ty.num() && b.ty.num() && a.ty != Na && b.ty != Na && !(a.konst && b.konst) {
                    pair = Some(format!("let (a_, b_) = ({}, {}); ", num(&a), num(&b)));
                    self.binary(op, Exp { code: "a_".into(), ..a }, Exp { code: "b_".into(), ..b })
                } else { self.binary(op, a, b) }
            }
            _ => self.expr(x)?,
        };
        if e.ty != Bool || e.konst { return Ok(e) }      // what never changes is no condition
        let l = self.watch.as_mut().expect("asked above");
        l.push((x.line, to.into(), say(x)));
        e.code = format!("{{ {}let v_ = {}; g.cx.saw({}, {}, v_) }}", pair.as_deref().unwrap_or(""), e.code, l.len() - 1, if pair.is_some() { "na(a_) || na(b_)" } else { "false" });
        Ok(e)
    }
    /// One side of and / or is a condition of its own; a and b and c is one row of three.
    fn side(&mut self, op: &str, x: &X) -> R<Exp> { if matches!(&x.e, Ex::Bin(o, ..) if *o == op) { self.expr(x) } else { self.cond(x, "") } }
    fn expr_(&mut self, x: &X) -> R<Exp> {
        Ok(match &x.e {
            Ex::Num(v, i) => self.k(if *i { Int } else { Float }, format!("{v:?}")),
            Ex::Str(s) => self.k(Str, format!("{s:?}")),
            Ex::Color => self.bad(DRAWN),
            Ex::Name(n) if n == "true" || n == "false" => self.k(Bool, n.clone()),
            Ex::Name(n) if n == "na" && self.find(n).is_none() => self.k(Na, "Na::na()"),
            Ex::Name(n) => match self.find(n) { Some(v) => self.read(v), None => self.builtin(n)? },
            Ex::Attr(o, f) => {
                if let Some(r) = root(o) { if self.find(r).is_none() { let n = dotted(x).expect("name"); return self.builtin(&n) } }
                let o = self.expr(o)?;
                let Obj(t) = o.ty else { return Ok(self.lose(&[o], DRAWN)) };
                let Some(v) = self.field(t, f) else { return Err(Fail::new(x.line, format!("type {} has no field {f}", self.funs[t].name))) };
                let ty = self.vars[v].ty.clone();
                if ty.has_no() { return Ok(self.lose(&[o], DRAWN)) }
                let mut e = self.mix(ty.clone(), format!("{}.get(|o_| o_.{}{})", bare(&o.code), safe(f), if ty.shared() { ".clone()" } else { "" }), &[&o]);
                e.d.reads.push(v);
                if matches!(ty, Arr(_) | Map(..)) { e.refs.push(v) }
                e
            }
            Ex::Index(a, k) => self.past(a, k)?,
            Ex::Call(f, g, args) => self.call(f, g, args)?,
            Ex::Bin(op @ ("and" | "or"), a, b) if self.watch.is_some() => {
                let a = self.side(op, a)?;
                let was = self.lazy;
                self.lazy |= self.version >= 6;
                let b = self.side(op, b);
                self.lazy = was;
                self.binary(op, a, b?)
            }
            Ex::Bin(op, a, b) => { let a = self.expr(a)?; let b = if self.version >= 6 && matches!(*op, "and" | "or") { self.later(b)? } else { self.expr(b)? }; self.binary(op, a, b) }
            Ex::Un(op, a) => {
                let a = self.expr(a)?;
                match *op {
                    "not" => { let a = self.cast(a, &Bool); self.mix(a.ty.clone(), format!("!({})", a.code), &[&a]) }
                    _ if !a.ty.num() => { let b = self.mark(a, "a sign on something that is not a number"); Exp { ty: No, ..b } }
                    "-" => { let (ty, c) = if a.ty == Na { (Float, "NAN".into()) } else { (a.ty.clone(), a.code.clone()) }; self.mix(ty, format!("(-{c})"), &[&a]) }
                    _ => a,
                }
            }
            Ex::Tern(c, a, b) => {
                let c = self.expr(c)?;
                let c = self.cast(c, &Bool);
                let (a, b) = (self.later(a)?, self.later(b)?);
                let ty = Self::both(&a.ty, &b.ty);
                let (a, b) = (self.cast(a, &ty), self.cast(b, &ty));
                let mut e = self.mix(if a.ty == No || b.ty == No { No } else { ty }, format!("(if {} {{ {} }} else {{ {} }})", c.code, a.code, b.code), &[&c, &a, &b]);
                e.refs = a.refs.iter().chain(&b.refs).copied().collect();
                e
            }
            Ex::Tuple(v) => {
                let v = v.iter().map(|x| self.expr(x)).collect::<R<Vec<_>>>()?;
                let code = format!("({},)", v.iter().map(|e| e.code.as_str()).collect::<Vec<_>>().join(", "));
                let mut e = self.mix(Tup(v.iter().map(|e| e.ty.clone()).collect()), code, &v.iter().collect::<Vec<_>>());
                e.refs = v.iter().flat_map(|e| e.refs.clone()).collect();
                e
            }
            Ex::Block(_) => return Err(Fail::new(x.line, "the value of an if, switch or for in this place")),
        })
    }
    /// An expression at a place that is not always computed.
    fn later(&mut self, x: &X) -> R<Exp> { let was = std::mem::replace(&mut self.lazy, true); let e = self.expr(x); self.lazy = was; e }
    fn binary(&mut self, op: &str, a: Exp, b: Exp) -> Exp {
        if a.ty == No || b.ty == No { let e = self.mix(No, "()".into(), &[&a, &b]); return self.mark(e, DRAWN) }
        let (x, y) = (&a.code, &b.code);
        let strs = |t: &Ty| matches!(t, Str | Enum(_));
        match op {
            "and" | "or" => {
                let (a, b) = (self.cast(a, &Bool), self.cast(b, &Bool));
                // v5 always computes both sides, v6 does not call the right one when the left one settles it
                let o = match (op, self.version) { ("and", 6) => "&&", ("or", 6) => "||", ("and", _) => "&", _ => "|" };
                self.mix(if a.ty == No || b.ty == No { No } else { Bool }, format!("({} {o} {})", a.code, b.code), &[&a, &b])
            }
            "==" | "!=" => {
                let f = if op == "==" { "eq" } else { "ne" };
                if a.ty.num() && b.ty.num() { return self.mix(Bool, format!("{f}({}, {})", num(&a), num(&b)), &[&a, &b]) }
                if a.ty == Na || b.ty == Na || a.ty == b.ty && (strs(&a.ty) || a.ty == Bool) {
                    let (x, y) = if a.ty == Na { (y, x) } else { (x, y) };
                    if a.ty == Bool && b.ty == Na || a.ty == Na && b.ty == Bool || a.ty.shared() || b.ty.shared() { let e = self.mix(Bool, "false".into(), &[&a, &b]); return self.mark(e, "a comparison with na") }
                    return self.mix(Bool, format!("({x} {op} {y})"), &[&a, &b]);
                }
                let e = self.mix(No, "()".into(), &[]);
                let mut e = Exp { ty: No, ..e };
                e.d.bad = Some(Fail::new(self.line, format!("a comparison of different types: {:?} · {:?}", a.ty, b.ty)));
                e
            }
            "<" | ">" | "<=" | ">=" if a.ty.num() && b.ty.num() => { let f = match op { "<" => "lt", ">" => "gt", "<=" => "le", _ => "ge" }; self.mix(Bool, format!("{f}({}, {})", num(&a), num(&b)), &[&a, &b]) }
            "+" if (a.ty == Str || a.ty == Na) && (b.ty == Str || b.ty == Na) && !(a.ty == Na && b.ty == Na) => self.mix(Str, format!("cat({x}, {y})"), &[&a, &b]),
            _ if a.ty.num() && b.ty.num() => {
                let int = a.ty == Int && b.ty == Int;
                let (x, y) = (num(&a), num(&b));
                if op == "/" && int && self.version < 6 && a.konst && b.konst { return self.mix(Int, format!("f64::trunc({x} / {y})"), &[&a, &b]) }
                self.mix(if int && op != "/" { Int } else { Float }, format!("({x} {op} {y})"), &[&a, &b])
            }
            _ => { let e = self.mix(No, "()".into(), &[&a, &b]); self.mark(Exp { d: Deps { bad: None, ..e.d }, ..e }, format!("the types on both sides of {op}: {:?} · {:?}", a.ty, b.ty)) }
        }
    }
    fn field(&self, t: usize, f: &str) -> Option<usize> { self.funs[t].params.iter().copied().find(|v| self.vars[*v].name == f) }

    /// Inside a function, [k] of an outer var = the value on the bar where the function of this site was called k times ago (confirmed by two TV net profits). Turned into how many bars back that is.
    /// close[k], or an outer value that is not a var, is k bars back on the chart (f2() => close[1] in the Pine manual).
    fn back(&mut self, e: &mut Exp, k: &str) -> String {
        if self.owner == 0 { return k.into() }
        self.funs[self.owner].looks = true;
        e.d.state.push(("seen".into(), "Seen".into()));
        format!("self.seen.back(g.cx.bar_index, {k})")
    }
    /// A constant is na too on bars that have no past, a constant condition false.
    fn past_of_const(&self, x: Exp, k: &Exp) -> Exp {
        if !matches!(x.ty, Int | Float | Bool) || k.konst && k.code.parse() == Ok(0.0) { return x }
        self.mix(x.ty.clone(), if x.ty == Bool { format!("(if lt(g.cx.bar_index, {}) {{ false }} else {{ {} }})", num(k), x.code) } else { format!("(if lt(g.cx.bar_index, {}) {{ NAN }} else {{ {} }})", num(k), num(&x)) }, &[&x, k])
    }
    /// The value of a name k bars ago.
    fn past_of(&mut self, v: usize, k: &Exp) -> R<Exp> {
        let kc = num(k);
        if self.vars[v].konst.is_some() { let e = self.read(v); return Ok(self.past_of_const(e, k)) }
        let now = self.read(v);
        if now.ty.shared() || matches!(now.ty, Tup(_)) { let e = self.mix(No, "()".into(), &[&now]); return Ok(self.mark(e, "the history of an array or an object")) }
        let mut e = self.mix(now.ty.clone(), String::new(), &[&now, k]);
        let kc = if self.vars[v].owner == 0 && self.vars[v].kept { self.back(&mut e, &kc) } else { kc };
        e.code = early(&kc, |k| format!("{}.at(g.cx.bar_index, || {}, {k})", self.vars[v].h, now.code));
        e.d.hist.push(v);
        if self.vars[v].in_loop { e = self.mark(e, "the history of a variable declared inside a loop") }
        self.funs[self.owner].stateful |= self.vars[v].owner == self.owner && self.owner != 0;
        Ok(e)
    }
    /// a[k] — the value k bars ago.
    fn past(&mut self, a: &X, k: &X) -> R<Exp> {
        let k = self.expr(k)?;
        let k = self.cast(k, &Int);
        let kc = num(&k);
        let v = match &a.e {
            Ex::Name(n) if self.find(n).is_some() => self.find(n),
            Ex::Name(_) | Ex::Attr(..) if root(a).is_some_and(|r| self.find(r).is_none()) => {
                let n = dotted(a).expect("name");
                let e = self.builtin(&n)?;
                if e.konst || e.ty == No { return Ok(e) }
                match VARS.get(n.as_str()) {
                    Some((_, _, p)) if !p.is_empty() => { let mut e2 = self.mix(e.ty.clone(), early(&kc, |k| p.replace("{k}", k)), &[&k]); e2.konst = false; return Ok(e2) }
                    Some(_) => Some(self.series(&n, e)),
                    None => None,
                }
            }
            _ => None,
        };
        if let Some(v) = v { return self.past_of(v, &k) }
        // even in a branch of ?: or on the right of and/or in v6, the past of an expression piles up on every bar — always computed before this statement and given a name
        if self.lazy && self.loops.len() == self.base_loop {
            let cur = self.cur;
            let id = self.open(self.line);
            self.lazy = false;
            let x = self.expr(a);
            self.lazy = true;
            let x = x?;
            if !x.konst && !x.ty.shared() && !matches!(x.ty, No | Na | Tup(_)) {
                let v = self.declare("always_", x.ty.clone(), First::Let);
                self.close(id, Kind::Set(v, x, First::Let));
                self.scopes.last_mut().expect("scope").remove("always_");
                self.cur = cur;
                return self.past_of(v, &k);
            }
            self.cur = cur;
        }
        let x = self.expr(a)?;
        if x.konst || x.ty == No { return Ok(self.past_of_const(x, &k)) }
        if x.ty.shared() || matches!(x.ty, Tup(_)) { let e = self.mix(No, "()".into(), &[&x]); return Ok(self.mark(e, "the history of an array or an object")) }
        let mut e = self.mix(x.ty.clone(), String::new(), &[&x, &k]);
        let s = self.state(&mut e, &format!("Ser<{}>", rust(&x.ty, &self.funs)));
        e.code = format!("{{ let x_ = {}; let k_ = {kc}; {s}.step(g.cx.bar_index, x_, k_) }}", x.code);
        Ok(e)
    }
    /// Built-in variables stored bar by bar (position_size[1] and the like) — always computed at the top of the body.
    fn series(&mut self, n: &str, e: Exp) -> usize {
        if let Some(v) = self.series.get(n) { return *v }
        let name = n.replace('.', "_");
        let v = self.var(&name, e.ty.clone(), 0);
        (self.vars[v].place, self.vars[v].h, self.vars[v].in_loop) = (format!("g.{name}_{v}"), format!("g.h_{name}_{v}"), false);
        let id = self.infos.len();
        self.infos.push(Info { line: self.line, d: e.d.clone(), writes: vec![v], ..Info::default() });
        self.funs[0].body.push(Stm { id, k: Kind::Set(v, e, First::Let) });
        self.series.insert(n.into(), v);
        v
    }
    fn builtin(&mut self, n: &str) -> R<Exp> {
        if let Some((t, c, _)) = VARS.get(n) {
            let ty = match t { 'f' => Float, 'i' => Int, 'b' => Bool, _ => Str };
            let mut e = self.e(ty, *c);
            if let Some((name, rest)) = c.strip_prefix('@').and_then(|c| c.split_once('.')) {
                // a variable, not a call: one for the whole script, and it goes on with every bar, also where the branch that reads it does not run
                let was = (std::mem::replace(&mut self.owner, 0), std::mem::replace(&mut self.base_loop, self.loops.len()));
                let s = self.state(&mut e, &format!("ta::{name}"));
                (self.owner, self.base_loop) = was;
                e.code = format!("{s}.{rest}");
                let v = self.series(n, e);
                return Ok(self.read(v));
            }
            if c.contains("g.bk") { e.d.reads.push(BK) }
            e.konst = !c.contains("g.") && !c.starts_with('@');
            return Ok(e);
        }
        if let Some((e, f)) = n.split_once('.') {
            if let Some(v) = self.enums.get(e) { if v.iter().any(|x| x == f) { return Ok(self.k(Enum(e.into()), format!("{n:?}"))) } return Err(Fail::new(self.line, format!("enum {e} has no {f}"))) }
            match n { "barmerge.gaps_on" | "barmerge.lookahead_on" => return Ok(self.k(Bool, "true")), "barmerge.gaps_off" | "barmerge.lookahead_off" => return Ok(self.k(Bool, "false")), _ => {} }
            if e == "currency" { return Ok(self.k(Str, format!("{f:?}"))) }
            if table::DRAW_NS.contains(&e) { return Ok(self.bad(DRAWN)) }
        }
        if let Some(why) = table::known_unsupported(n) { return Ok(self.bad(format!("{n}: {why}"))) }
        Err(Fail::new(self.line, format!("unknown name {n}")))
    }

    // ── Calling functions ──
    fn call(&mut self, f: &X, generic: &[Tr], args: &[(Option<String>, X)]) -> R<Exp> {
        let hint = self.hint.take();
        if let Ex::Attr(o, m) = &f.e {
            let var = root(o).and_then(|r| self.find(r));
            let full = dotted(f);
            // a method of a variable — when a variable is named like a drawing or a namespace (line = line.new()), the namespace comes first
            let ns = full.as_deref().is_some_and(|n| matches!(o.e, Ex::Name(_)) && (FNS.contains_key(n) || table::known_unsupported(n).is_some() || n.split_once('.').is_some_and(|(a, _)| table::DRAW_NS.contains(&a) && var.is_some_and(|v| self.vars[v].ty.has_no()))));
            if var.is_some() && !ns || root(o).is_none() { return self.method(o, m, args) }
            if let Some((t, m)) = full.as_deref().and_then(|n| n.split_once('.')) { if let Some(k) = self.types.get(t).copied() { return self.make(k, m, args) } }
        }
        let Some(name) = dotted(f) else { return Err(Fail::new(self.line, "an expression that cannot be called")) };
        if self.defs.contains_key(&name) { let a = self.args(args)?; return self.user(&name, a, args) }
        if name.starts_with("input") && (name == "input" || name.starts_with("input.")) { return self.input(&name, hint, args) }
        match name.as_str() {
            "indicator" | "strategy" | "library" => return self.declaration(&name, args),
            "request.security" => return self.security(args),
            "na" => {
                let a = self.args(args)?;
                let [(_, x)] = &a[..] else { return Err(Fail::new(self.line, "the argument of na()")) };
                if x.ty == No { let l = self.lose(&[x.clone()], DRAWN); return Ok(l) }
                if x.ty == Bool { let e = self.mix(Bool, "false".into(), &[x]); return Ok(self.mark(e, "na() of a bool")) }
                return Ok(match x.ty { Na => self.k(Bool, "true"), Int | Float => self.mix(Bool, format!("na({})", x.code), &[x]), _ => self.mix(Bool, format!("{}.is_na()", bare(&x.code)), &[x]) });
            }
            "math.max" | "math.min" | "math.avg" => {
                let a = self.args(args)?;
                let whole = name != "math.avg" && a.iter().all(|a| a.1.ty == Int);
                let a: Vec<Exp> = a.into_iter().map(|a| self.cast(a.1, &Float)).collect();
                if a.is_empty() { return Err(Fail::new(self.line, format!("the arguments of {name}"))) }
                let ty = if a.iter().any(|e| e.ty == No) { No } else if whole { Int } else { Float };
                return Ok(self.mix(ty, format!("{}(&[{}])", &name[5..], a.iter().map(num).collect::<Vec<_>>().join(", ")), &a.iter().collect::<Vec<_>>()));
            }
            "timestamp" if args.len() == 1 => {
                if let Ex::Str(s) = &args[0].1.e { return match crate::rt::date_text(s) { Some(t) => Ok(self.k(Int, format!("{t:?}"))), None => Ok(self.bad(format!("a date that cannot be read {s:?}"))) } }
            }
            "runtime.error" => { self.drops.push((name, self.line)); let a = self.args(args)?; let a: Vec<Exp> = a.into_iter().map(|a| a.1).collect(); let e = self.lose(&a, DRAWN); return Ok(Exp { ty: Void, ..e }) }
            _ => {}
        }
        if table::PLOTS.contains(&name.as_str()) { return self.plot(&name, args) }
        if let Some(t) = name.strip_prefix("array.new") { return self.array_new(t, generic, args) }
        if name == "array.from" {
            let a: Vec<Exp> = self.args(args)?.into_iter().map(|a| a.1).collect();
            let ty = a.iter().fold(Na, |t, e| Self::both(&t, &e.ty));
            let ty = if ty == Na { Float } else { ty };
            let a: Vec<Exp> = a.into_iter().map(|e| self.cast(e, &ty)).collect();
            return Ok(self.mix(Arr(Box::new(ty)), format!("Arr::from(vec![{}])", a.iter().map(|e| e.code.as_str()).collect::<Vec<_>>().join(", ")), &a.iter().collect::<Vec<_>>())).map(|e| Exp { konst: false, ..e });
        }
        if name == "map.new" {
            let [k, v] = generic else { return Err(Fail::new(self.line, "type of map.new")) };
            let (k, v) = (self.ty(k)?, self.ty(v)?);
            if k.has_no() || v.has_no() { return Ok(self.bad(DRAWN)) }
            return Ok(self.e(Map(Box::new(k), Box::new(v)), "Map::new()"));
        }
        let mut a = self.args(args)?;
        if let Some(m) = name.strip_prefix("map.") { let a: Vec<Exp> = a.into_iter().map(|a| a.1).collect(); return self.map(m, a) }
        if name.starts_with("strategy.") && ORDERS.contains_key(name.as_str()) {
            let when = a.iter().position(|x| x.0.as_deref() == Some("when")).map(|k| a.remove(k).1);
            let mut e = self.table(&name, &ORDERS[name.as_str()], a)?;
            if e.ty == No { e.d.bad.get_or_insert(Fail::new(self.line, format!("the arguments of {name}"))); }
            if let Some(w) = when { let w = self.cast(w, &Bool); e = self.mix(Void, format!("if {} {{ {} }}", w.code, e.code), &[&w, &e]) }
            e.ty = Void;
            e.d.writes.push(BK);
            return Ok(e);
        }
        if let Some(s) = FNS.get(name.as_str()) { return self.table(&name, s, a) }
        let a: Vec<Exp> = a.into_iter().map(|a| a.1).collect();
        if let Some((e, "tostring")) = name.split_once('.') { if e == "str" { return Ok(self.lose(&a, "text formatting")) } }
        let ns = name.split('.').next().unwrap_or("");
        if table::DRAW_FN.contains(&name.as_str()) || name.contains('.') && table::DRAW_NS.contains(&ns) {
            if !name.starts_with("color") { self.drops.push((name, self.line)) }
            return Ok(self.lose(&a, DRAWN));
        }
        // what changes the result just by being called cannot be dropped, even when its value is not used
        if let Some(why) = table::known_unsupported(&name).filter(|_| name.starts_with("strategy.risk.") || name.starts_with("array.")) { return Err(Fail::new(self.line, format!("{name}: {why}"))) }
        if let Some(why) = table::known_unsupported(&name) { return Ok(self.lose(&a, &format!("{name}: {why}"))) }
        Err(Fail::new(self.line, format!("unknown function {name}")))
    }
    fn args(&mut self, args: &[(Option<String>, X)]) -> R<Vec<(Option<String>, Exp)>> { args.iter().map(|(k, x)| Ok((k.clone(), self.expr(x)?))).collect() }
    /// A function of the table.
    fn table(&mut self, name: &str, sigs: &[Sig], args: Vec<(Option<String>, Exp)>) -> R<Exp> {
        let v6 = self.version >= 6;
        let fits = |t: &Ty, c: char, el: &Ty| matches!(t, No | Na) || match c { 'f' => t.num(), 'b' => *t == Bool || !v6 && t.num(), 's' | 'k' => *t == Str, 'a' => matches!(t, Arr(_)), 'A' => matches!(t, Arr(a) if a.num() || **a == No), 'B' => matches!(t, Arr(a) if **a == Bool), 'S' => matches!(t, Arr(a) if **a == Str), 'e' => t == el || t.num() && el.num() || *el == No, _ => true };
        let mut why = format!("{name}: the arguments do not fit");
        for s in sigs {
            let mut got: Vec<Option<&Exp>> = vec![None; s.params.len()];
            let mut ok = true;
            for (i, (k, e)) in args.iter().enumerate() {
                let p = match k { None => i, Some(k) => match s.params.iter().position(|p| p.0 == *k) { Some(p) => p, None if s.ret == "o" && table::COMMENT.contains(&k.as_str()) => continue, None => { ok = false; why = format!("{name}: unknown argument {k}"); break } } };
                if p >= got.len() || got[p].is_some() { ok = false; break }
                got[p] = Some(e);
            }
            let el = match got.first().and_then(|g| g.map(|e| &e.ty)) { Some(Arr(a)) => (**a).clone(), _ => No };
            // a bool or number in a place for text that is dropped is `when` (a condition) of v5 — dropped, it would order on every bar
            ok = ok && s.params.iter().zip(&got).all(|((n, c, d), g)| match g { Some(e) if *c == 'c' && n != "disable_alert" => matches!(e.ty, Str | Na | No), Some(e) => fits(&e.ty, *c, &el), None => d.is_some() || *c == 'c' });
            if !ok { continue }
            let mut a = vec![];
            for ((n, c, d), g) in s.params.iter().zip(got) {
                let ty = match c { 'f' => Float, 'b' => Bool, 's' | 'k' => Str, 'e' => el.clone(), _ => No };
                a.push((n, *c, match g { None => { let c = d.clone().unwrap_or_default(); let mut e = self.e(ty, c); e.konst = !e.code.contains("g."); e } Some(e) => if "aABSc".contains(*c) { e.clone() } else { self.cast(e.clone(), &ty) } }));
            }
            return Ok(self.fill(name, s, a, el));
        }
        if args.iter().any(|a| a.1.ty == No) { let a: Vec<Exp> = args.into_iter().map(|a| a.1).collect(); let w = a.iter().find_map(|e| e.d.bad.clone()); let mut e = self.lose(&a, DRAWN); if w.is_some() { e.d.bad = w } return Ok(e) }
        if why.contains("unknown argument") { return Err(Fail::new(self.line, why)) }
        let t: Vec<String> = args.iter().map(|a| format!("{:?}", a.1.ty)).collect();
        let a: Vec<Exp> = args.into_iter().map(|a| a.1).collect();
        Ok(self.lose(&a, &format!("{why} — {}", t.join(", "))))
    }
    fn fill(&mut self, name: &str, s: &Sig, a: Vec<(&String, char, Exp)>, el: Ty) -> Exp {
        let used: Vec<&(&String, char, Exp)> = a.iter().filter(|x| x.1 != 'c').collect();
        let mut ret = s.ret.as_str();
        let (mutates, slice) = (ret.ends_with('!'), ret.ends_with('~'));
        ret = ret.trim_end_matches(['!', '~']);
        let one = |c| match c { 'f' => Float, 'i' => Int, 'b' => Bool, 's' => Str, 'S' => Arr(Box::new(Str)), 'e' => el.clone(), 'a' => Arr(Box::new(el.clone())), _ => Void };
        let ty = if ret.len() > 1 { Tup(ret.chars().map(one).collect()) } else { one(ret.chars().next().unwrap_or('v')) };
        let mut e = self.mix(ty, "g.".into(), &used.iter().map(|x| &x.2).collect::<Vec<_>>());
        if mutates && name != "array.slice" { if let Some(x) = used.first() { e.d.muts.extend(&x.2.refs) } for x in &used[1..] { for r in x.2.refs.clone() { for m in e.d.muts.clone() { self.join(r, m) } } } }
        if matches!(e.ty, Arr(_)) { if let Some(x) = used.first() { if mutates || slice { e.refs.clone_from(&x.2.refs) } } }
        e.slice = slice;
        if s.code.contains("g.bk") { e.d.reads.push(BK) }
        // only formats like "#.##"
        if let Some(x) = used.iter().find(|x| x.1 == 'k') { let f = x.2.code.trim_matches('"'); if !x.2.konst || f.is_empty() || !f.chars().all(|c| "#0.".contains(c)) { return self.mark(e, "text formatting") } }
        // state
        let (mut code, mut from) = (s.code.clone(), 0);
        while let Some(p) = code[from..].find('@') {
            let p = p + from;
            let end = p + code[p..].find('.').expect("table");
            let st = self.state(&mut e, &format!("ta::{}", &code[p + 1..end]));
            code.replace_range(p..end, &st);
            from = p + st.len();
        }
        code = code.replace("$c", "&g.cx").replace("$b", "g.cx.bar_index").replace("$n", &self.infos.len().to_string()).replace("$6", if self.version >= 6 { "true" } else { "false" });
        // when an argument calls a function or is used twice, it is computed first
        let lift = used.iter().any(|x| x.2.code.contains('\u{1}') || x.2.code.contains("self.") && s.code.contains("{source}[")) || used.iter().any(|x| x.2.code.len() > 24 && code.matches(&format!("{{{}}}", x.0)).count() > 1);
        let mut pre = String::new();
        for (i, (n, _, x)) in used.iter().map(|x| (x.0, x.1, &x.2)).enumerate() {
            let ph = format!("{{{n}}}");
            let c = num(x);
            if lift { pre += &format!("let a{i}_ = {c}; "); code = code.replace(&ph, &format!("a{i}_")) }
            else if code.contains(&format!("{ph}.")) || code.contains(&format!("{ph}).")) { code = code.replace(&ph, &if x.ty.num() && (x.konst || c.contains("(if ")) { format!("({c} as f64)") } else { bare(&c).to_string() }) }
            else { code = code.replace(&ph, &c) }
        }
        e.code = if lift { format!("{{ {pre}{code} }}") } else { code };
        e.konst = used.iter().all(|x| x.2.konst) && !e.code.contains("g.") && !e.code.contains("self.") && !e.ty.shared();
        if e.ty.has_no() { let b = e.d.bad.take().unwrap_or(Fail::new(self.line, DRAWN)); e.d.bad = Some(b) }
        e
    }
    fn map(&mut self, m: &str, a: Vec<Exp>) -> R<Exp> {
        let Some(Map(k, v)) = a.first().map(|e| e.ty.clone()) else { return Ok(self.lose(&a, DRAWN)) };
        let (want, ty): (&[&Ty], Ty) = match m { "put" => (&[&k, &v], (*v).clone()), "get" | "remove" => (&[&k], (*v).clone()), "contains" => (&[&k], Bool), "size" => (&[], Int), "clear" => (&[], Void), "keys" => (&[], Arr(k.clone())), "values" => (&[], Arr(v.clone())), _ => return Ok(self.lose(&a, &format!("map.{m}"))) };
        if a.len() != want.len() + 1 { return Err(Fail::new(self.line, format!("the arguments of map.{m}"))) }
        let a: Vec<Exp> = a.into_iter().enumerate().map(|(i, e)| if i == 0 { e } else { self.cast(e, want[i - 1]) }).collect();
        let code = format!("{{ let m_ = {}; {}m_.{m}({}) }}", a[0].code, a[1..].iter().enumerate().map(|(i, e)| format!("let a{i}_: {} = {}; ", rust(want[i], &self.funs), e.code)).collect::<String>(), (1..a.len()).map(|i| format!("a{}_", i - 1)).collect::<Vec<_>>().join(", "));
        let mut e = self.mix(ty, code, &a.iter().collect::<Vec<_>>());
        if matches!(m, "put" | "remove" | "clear") { e.d.muts.extend(&a[0].refs) }
        e.konst = false;
        Ok(e)
    }
    fn array_new(&mut self, t: &str, generic: &[Tr], args: &[(Option<String>, X)]) -> R<Exp> {
        let ty = match (t.strip_prefix('_'), generic) { (Some(n), _) => self.ty(&Tr { name: n.into(), args: vec![] })?, (None, [g]) => self.ty(g)?, _ => return Err(Fail::new(self.line, "type of array.new")) };
        let a = self.args(args)?;
        if ty.has_no() { let a: Vec<Exp> = a.into_iter().map(|a| a.1).collect(); let b = self.lose(&a, DRAWN); return Ok(Exp { ty: Arr(Box::new(No)), ..b }) }
        let pick = |n: &str, i: usize| a.iter().enumerate().find(|(j, (k, _))| k.as_deref() == Some(n) || k.is_none() && *j == i).map(|x| x.1 .1.clone());
        let (n, x) = (pick("size", 0).unwrap_or(self.k(Int, "0.0")), pick("initial_value", 1).unwrap_or(self.k(Na, "Na::na()")));
        let (n, x) = (self.cast(n, &Int), self.cast(x, &ty));
        let mut e = self.mix(Arr(Box::new(ty.clone())), format!("Arr::<{}>::new({}, {})", rust(&ty, &self.funs), num(&n), x.code), &[&n, &x]);
        e.konst = false;
        Ok(e)
    }
    fn method(&mut self, o: &X, m: &str, args: &[(Option<String>, X)]) -> R<Exp> {
        let o = self.expr(o)?;
        let mut a = vec![(None, o.clone())];
        if self.defs.get(m).is_some_and(|v| v.iter().any(|d| d.3)) && !matches!(&o.ty, Arr(_) if FNS.contains_key(format!("array.{m}").as_str())) { a.extend(self.args(args)?); let mut raw = vec![(None, X { e: Ex::Color, line: self.line })]; raw.extend(args.iter().cloned()); return self.user(m, a, &raw) }
        a.extend(self.args(args)?);
        match &o.ty {
            Arr(_) => { let n = format!("array.{m}"); match FNS.get(n.as_str()) { Some(s) => self.table(&n, s, a), None => match table::known_unsupported(&n) { Some(w) => Err(Fail::new(self.line, format!("{n}: {w}"))), None => Err(Fail::new(self.line, format!("unknown function {n}"))) } } }
            Map(..) => { let a = a.into_iter().map(|a| a.1).collect(); self.map(m, a) }
            Obj(_) if m == "copy" => { let mut e = self.mix(o.ty.clone(), format!("{}.copy()", bare(&o.code)), &[&o]); e.konst = false; Ok(e) }
            No => { let a: Vec<Exp> = a.into_iter().map(|a| a.1).collect(); let (line, why) = o.d.bad.map_or((self.line, DRAWN.to_string()), |b| (b.line, b.why)); if why == DRAWN { self.drops.push((format!(".{m}"), self.line)) } let mut e = self.lose(&a, &why); e.d.bad = Some(Fail::new(line, why)); Ok(e) }
            t => Err(Fail::new(self.line, format!("unknown method {t:?}.{m}"))),
        }
    }
    /// Type.new(…) and Type.copy(x).
    fn make(&mut self, k: usize, m: &str, args: &[(Option<String>, X)]) -> R<Exp> {
        let a = self.args(args)?;
        if m == "copy" { if let [(_, o)] = &a[..] { return Ok(self.mix(Obj(k), format!("{}.copy()", bare(&o.code)), &[o])).map(|e| Exp { konst: false, ..e }) } }
        if m != "new" { return Err(Fail::new(self.line, format!("unknown function {}.{m}", self.funs[k].name))) }
        let params = self.funs[k].params.clone();
        let mut got: Vec<Option<Exp>> = vec![None; params.len()];
        for (i, (n, e)) in a.into_iter().enumerate() {
            let p = match &n { None => i, Some(n) => params.iter().position(|v| self.vars[*v].name == *n).ok_or(Fail::new(self.line, format!("type {} has no field {n}", self.funs[k].name)))? };
            if p >= got.len() { return Err(Fail::new(self.line, "too many arguments for <type>.new")) }
            got[p] = Some(e);
        }
        for (p, d) in self.fields[k].clone().into_iter().enumerate() { if got[p].is_none() { got[p] = Some(match d.def { Some(x) => self.expr(&x)?, None => self.k(Na, "Na::na()") }) } }
        Ok(self.site(k, got, Obj(k)))
    }
    /// Makes one call site. Its arguments are kept with it, and only those used become code.
    fn site(&mut self, fun: usize, args: Vec<Option<Exp>>, ty: Ty) -> Exp {
        let c = self.calls.len();
        let mut e = self.e(ty, hole(c));
        e.d.calls.push(c);
        let mut out = vec![];
        for (p, a) in args.into_iter().enumerate() {
            let v = self.funs[fun].params[p];
            let to = self.vars[v].ty.clone();
            let a = a.map(|a| { let a = if to == No { a } else { self.cast(a, &to) }; for r in a.refs.clone() { self.join(r, v) } for k in a.d.calls.clone() { self.calls[k].within = Some((c, p)) } e.d.muts.extend(&a.d.muts); e.d.writes.extend(&a.d.writes); a });
            out.push(a);
        }
        if !self.funs[fun].obj && (!e.d.muts.is_empty() || !e.d.writes.is_empty()) { e = self.mark(e, "an array is changed inside the arguments of a function") }
        self.calls.push(Call { fun, args: out, stm: self.cur, used: true, within: None, lost: false, lazy: self.lazy, plain: self.parents.is_empty() });
        for k in 0..self.calls.len() - 1 { if self.calls[k].within.is_some_and(|w| w.0 == c) { self.calls[k].stm = self.cur } }
        e
    }
    fn user(&mut self, name: &str, args: Vec<(Option<String>, Exp)>, raw: &[(Option<String>, X)]) -> R<Exp> {
        // of several with the same name, the type of the first argument and the number of arguments decide
        let defs = self.defs[name].clone();
        let mut pick = None;
        for d in &defs {
            if args.len() > d.1.len() || args.iter().any(|a| a.0.as_ref().is_some_and(|k| d.1.iter().all(|p| p.name != *k))) || d.1.iter().enumerate().any(|(i, p)| p.def.is_none() && i >= args.len()) && args.iter().all(|a| a.0.is_none()) { continue }
            let mut ok = true;
            for (p, a) in d.1.iter().zip(&args) { if let (Some(t), None) = (&p.ty, &a.0) { let t = self.ty(t)?; ok &= t == a.1.ty || matches!(a.1.ty, Na | No) || t.num() && a.1.ty.num() || defs.len() == 1 } }
            if ok { pick = Some(d.clone()); break }
        }
        let Some((k, params, body, _)) = pick else { return Err(Fail::new(self.line, format!("the arguments of function {name} do not fit"))) };
        let mut got: Vec<Option<(Exp, Option<X>)>> = vec![None; params.len()];
        for (i, (n, e)) in args.into_iter().enumerate() { let p = n.map_or(i, |n| params.iter().position(|p| p.name == n).expect("seen above")); got[p] = Some((e, raw.get(i).map(|r| r.1.clone()))) }
        for (g, p) in got.iter_mut().zip(&params) { if g.is_none() { let Some(d) = &p.def else { return Err(Fail::new(self.line, format!("function {name} lacks the argument {}", p.name))) }; *g = Some((self.expr(d)?, None)) } }
        let mut tys = vec![];
        for (g, p) in got.iter().zip(&params) { let e = &g.as_ref().expect("filled").0; tys.push(match &p.ty { Some(t) => self.ty(t)?, None => match &e.ty { Na => Float, Int => Float, t => t.clone() } }) }
        if self.busy.contains(&k) { return Err(Fail::new(self.line, format!("function {name} calls itself"))) }
        let whys: Vec<Option<Fail>> = got.iter().map(|g| g.as_ref().and_then(|g| g.0.d.bad.clone())).collect();
        if self.heavy.contains(name) { return self.inline(k, &params, &body, got.into_iter().map(|g| g.expect("filled").0).collect(), &tys) }
        let label = format!("{name}_{k}");
        let fun = if let Some(f) = self.funs.iter().position(|f| f.name == label && f.key == tys) { f } else {
            let f = self.funs.len();
            self.funs.push(Fun { name: label, obj: false, params: vec![], body: vec![], ret: None, key: tys.clone(), stateful: false, looks: false });
            self.fields.push(vec![]);
            let globals = self.scopes[0].clone();
            let lazy = std::mem::take(&mut self.lazy);
            let (scopes, outs, parents, loops, cur, owner, line, base) = (std::mem::replace(&mut self.scopes, vec![globals, HashMap::new()]), std::mem::replace(&mut self.outs, vec![vec![]]), std::mem::take(&mut self.parents), std::mem::take(&mut self.loops), self.cur, self.owner, self.line, std::mem::replace(&mut self.base_loop, 0));
            self.owner = f;
            self.busy.push(k);
            for ((p, t), w) in params.iter().zip(&tys).zip(whys) { let v = self.declare(&p.name, t.clone(), First::Let); (self.vars[v].param, self.vars[v].why) = (Some(f), if t.has_no() { w } else { None }); self.funs[f].params.push(v) }
            let r = self.var("ret", Na, f);
            let id = self.open(line);
            let e = self.k(Na, "Na::na()");
            self.close(id, Kind::Set(r, e, First::Let));
            self.body(&body, Some(r))?;
            self.busy.pop();
            self.funs[f].body = self.outs.pop().expect("slot");
            if self.vars[r].ty == Na { self.vars[r].ty = Float }
            if self.vars[r].ty != Void { self.funs[f].ret = Some(r) }
            (self.scopes, self.outs, self.parents, self.loops, self.cur, self.owner, self.line, self.base_loop) = (scopes, outs, parents, loops, cur, owner, line, base);
            self.lazy = lazy;
            f
        };
        if self.funs[fun].stateful { self.funs[self.owner].stateful = true }
        if self.funs[fun].looks { self.funs[self.owner].looks = true }
        let ret = self.funs[fun].ret;
        let ty = ret.map_or(Void, |r| self.vars[r].ty.clone());
        let mut e = self.site(fun, got.into_iter().map(|g| g.map(|g| g.0)).collect(), ty.clone());
        if self.funs[fun].stateful && self.loops.len() > self.base_loop { e = self.mark(e, format!("function {name}, which builds up history, inside a loop")) }
        if ty.has_no() { let w = ret.and_then(|r| self.vars[r].why.clone()).unwrap_or(Fail::new(self.line, DRAWN)); e.d.bad.get_or_insert(w); }
        if matches!(ty, Arr(_) | Map(..)) { e.refs.extend(ret) }
        if let (Tup(v), Some(r)) = (&ty, ret) { if v.iter().any(Ty::shared) { e.refs.push(r) } }
        Ok(e)
    }
    /// A function with request.security in it: makes the arguments variables and writes the body out here.
    fn inline(&mut self, k: usize, params: &[Param], body: &[St], args: Vec<Exp>, tys: &[Ty]) -> R<Exp> {
        if self.owner != 0 || self.loops.len() > self.base_loop { return Ok(self.lose(&args, "request.security inside a loop or a function")) }
        let (cur, line) = (self.cur, self.line);
        let globals = self.scopes[0].clone();
        let scopes = std::mem::replace(&mut self.scopes, vec![globals, HashMap::new()]);
        self.busy.push(k);
        for ((p, e), t) in params.iter().zip(args).zip(tys) {
            let id = self.open(line);
            for c in e.d.calls.clone() { self.move_call(c, id) }
            let e = if *t == No { e } else { self.cast(e, t) };
            let v = self.declare(&p.name, t.clone(), First::Let);
            if e.konst && !t.has_no() && e.ty != Na { self.vars[v].konst = Some(e.clone()) }
            self.set(id, v, e, First::Let);
        }
        let id = self.open(line);
        let r = self.declare("__r", Na, First::Let);
        let e = self.k(Na, "Na::na()");
        self.close(id, Kind::Set(r, e, First::Let));
        self.body(body, Some(r))?;
        self.busy.pop();
        self.scopes = scopes;
        (self.cur, self.line) = (cur, line);
        if self.vars[r].ty == Na { self.vars[r].ty = Float }
        if self.vars[r].ty == Void { return Ok(self.e(Void, "()")) }
        Ok(self.read(r))
    }
    fn move_call(&mut self, c: usize, id: usize) { self.calls[c].stm = id; for a in self.calls[c].args.iter().flatten().flat_map(|a| a.d.calls.clone()).collect::<Vec<_>>() { self.move_call(a, id) } }

    // ── Special functions ──
    fn declaration(&mut self, name: &str, args: &[(Option<String>, X)]) -> R<Exp> {
        if name == "library" { return Err(Fail::new(self.line, "libraries are not converted")) }
        self.declared = true;
        self.strategy = name == "strategy";
        let a = self.args(args)?;
        for (i, (k, e)) in a.into_iter().enumerate() {
            let k = k.or_else(|| if self.strategy { STRATEGY.get(i).map(|s| s.to_string()) } else { None }).unwrap_or_default();
            if !self.strategy { if k == "timeframe" && e.code != "\"\"" { return Err(Fail::new(self.line, "indicator(timeframe): an indicator that runs on another timeframe")) } continue }
            if !STRATEGY.contains(&k.as_str()) { return Err(Fail::new(self.line, format!("strategy(): unknown argument {k}"))) }
            let no = |w: &str| Err(Fail::new(self.line, format!("strategy({k}): {w}")));
            match k.as_str() {
                "calc_on_every_tick" | "calc_on_order_fills" | "use_bar_magnifier" if e.code != "false" => return no("uses values from inside the bar"),
                "fill_orders_on_standard_ohlc" if e.code != "false" => {}
                "currency" if !["\"NONE\"", "\"USD\"", "\"USDT\""].contains(&e.code.as_str()) => return no("conversion of the account currency — it changes sizes and P&L (US dollar only)"),
                "backtest_fill_limits_assumption" if e.code != "0.0" => return no("a setting for how many ticks past a limit price count as a fill"),
                "pyramiding" | "default_qty_type" | "default_qty_value" | "initial_capital" | "slippage" | "commission_type" | "commission_value" | "process_orders_on_close" | "close_entries_rule" | "margin_long" | "margin_short" => { if !e.konst { return no("not a constant") } self.conf.push((k, e.code)) }
                _ => {}
            }
        }
        Ok(self.e(Void, "()"))
    }
    fn input(&mut self, name: &str, hint: Option<String>, args: &[(Option<String>, X)]) -> R<Exp> {
        let a = self.args(args)?;
        let d = a.iter().find(|x| x.0.is_none()).or_else(|| a.iter().find(|x| x.0.as_deref() == Some("defval"))).map(|x| x.1.clone());
        let Some(d) = d else { return Err(Fail::new(self.line, format!("{name} has no default value"))) };
        let kind = name.strip_prefix("input.").unwrap_or("");
        let ty = match kind { "int" | "time" => Int, "float" | "price" => Float, "bool" => Bool, "string" | "timeframe" | "symbol" | "session" | "text_area" => Str, "color" => return Ok(self.bad(DRAWN)), "source" | "" | "enum" => d.ty.clone(), _ => return Err(Fail::new(self.line, format!("unknown function {name}"))) };
        if kind == "source" || kind.is_empty() && !d.konst { let n = hint.unwrap_or_default(); self.notes.push(format!("line {} input {n} (series) = fixed at its default", self.line)); return Ok(d) }
        if ty == No { return Ok(self.bad(DRAWN)) }
        let d = self.cast(d, &ty);
        let code = d.code.replace("g.cx.sym.tz", "\"Etc/UTC\"");
        if d.ty == No { return Ok(d) }
        if code.contains("g.") || code.contains("self.") || code.contains('\u{1}') { return Ok(self.lose(&[d], &format!("the default value of {name} is not a constant"))) }
        let base = hint.unwrap_or(format!("line{}", self.line));
        let mut n = base.clone();
        let mut k = 1;
        while self.inputs.iter().any(|i| i.name == n) { k += 1; n = format!("{base}_{k}") }
        self.inputs.push(Input { name: n.clone(), ty: match ty { Bool => "bool", Str | Enum(_) => "S", _ => "f64" }, def: if code == "Na::na()" && ty.num() { "NAN".into() } else { code } });
        Ok(self.e(ty, format!("g.i.{}", safe(&n))))
    }
    fn plot(&mut self, name: &str, args: &[(Option<String>, X)]) -> R<Exp> {
        let a = self.args(args)?;
        let first = if name == "alertcondition" { "condition" } else { "series" };
        let get = |k: &str, i: usize| a.iter().enumerate().find(|(j, x)| x.0.as_deref() == Some(k) || x.0.is_none() && *j == i).map(|x| x.1 .1.clone());
        for (_, x) in a.iter().skip(1) { for c in x.d.calls.clone() { self.calls[c].lost = true } }
        let Some(e) = get(first, 0) else { return Err(Fail::new(self.line, format!("{name} has no value"))) };
        let title = get("title", 1).filter(|t| t.konst && t.ty == Str && t.code != "\"\"").map_or(format!("{name}_{}", self.line), |t| text(&t.code));
        let mut t = title.clone();
        let mut k = 1;
        while self.plots.iter().any(|p| p.0 == t) { k += 1; t = format!("{title} #{k}") }
        let e = match e.ty { Bool => { let c = format!("f64::from({})", e.code); Exp { ty: Float, code: c, ..e } } Na => Exp { ty: Float, code: "NAN".into(), ..e }, _ => self.cast(e, &Float) };
        // the value of a drawing becomes the statement right before this one
        let (cur, id) = (self.cur, self.open(self.line));
        for c in e.d.calls.clone() { self.move_call(c, id) }
        self.plots.push((t, id));
        self.close(id, Kind::Plot(self.plots.len() - 1, e));
        self.cur = cur;
        Ok(self.bad(DRAWN))
    }
    fn security(&mut self, args: &[(Option<String>, X)]) -> R<Exp> {
        const P: [&str; 8] = ["symbol", "timeframe", "expression", "gaps", "lookahead", "ignore_invalid_symbol", "currency", "calc_bars_count"];
        let mut got: [Option<Exp>; 8] = Default::default();
        for (i, (k, x)) in args.iter().enumerate() {
            let p = match k { None => i, Some(k) => P.iter().position(|p| p == k).ok_or(Fail::new(self.line, format!("request.security: unknown argument {k}")))? };
            if p >= 8 { return Err(Fail::new(self.line, "too many arguments for request.security")) }
            got[p] = Some(self.expr(x)?);
        }
        let [Some(sym), Some(tf), Some(e), gaps, look, ignore, cur, count] = got else { return Err(Fail::new(self.line, "the arguments of request.security")) };
        let all = [sym.clone(), tf.clone(), e.clone()];
        if look.is_some_and(|l| l.code != "false") { return Ok(self.lose(&all, "lookahead_on of request.security (future values)")) }
        if ignore.is_some_and(|l| l.code != "false") { return Ok(self.lose(&all, "ignore_invalid_symbol of request.security")) }
        if cur.is_some() || count.is_some() { return Ok(self.lose(&all, "currency or calc_bars_count of request.security")) }
        if self.owner != 0 || self.loops.len() > self.base_loop { return Ok(self.lose(&all, "request.security inside a loop or a function")) }
        let gaps = gaps.unwrap_or(self.k(Bool, "false"));
        let (sym, tf, gaps) = (self.cast(sym, &Str), self.cast(tf, &Str), self.cast(gaps, &Bool));
        if e.d.reads.iter().chain(&e.d.hist).any(|v| !self.vars[*v].field && self.vars[*v].param.is_none() && *v != BK && !self.vars[*v].place.starts_with("g.")) { return Ok(self.lose(&all, "a value declared inside a block is passed to request.security")) }
        let k = self.secs.len() + 1;
        let e = if e.ty == Na { Exp { ty: Float, code: "NAN".into(), ..e } } else { e };
        let ty = match &e.ty { Tup(v) => Tup(v.iter().map(|t| if *t == Na { Float } else { t.clone() }).collect()), t => t.clone() };
        if ty.has_no() || ty.shared() { let w = e.d.bad.clone().map_or("request.security returns an array or an object".to_string(), |b| b.why); return Ok(self.lose(&all, &w)) }
        // the expression passed becomes a statement of a body that runs on other bars (unit k) — before the present statement, at the outermost place
        let (cur, id) = (self.cur, self.open(self.line));
        self.infos[id].parent = None;
        for c in e.d.calls.clone() { self.move_call(c, id) }
        self.infos[id].d.add(&e.d);
        self.secs.push((id, ty.clone()));
        self.outs[0].push(Stm { id, k: Kind::Sec(e) });
        self.cur = cur;
        let rt = rust(&ty, &self.funs);
        let none = match &ty { Tup(v) => format!("({},)", v.iter().map(|_| "Na::na()").collect::<Vec<_>>().join(", ")), _ => "Na::na()".into() };
        let mut x = self.mix(ty, String::new(), &[&sym, &tf, &gaps]);
        let s = format!("sec{k}");
        x.d.state.push((s.clone(), format!("Sec<W, {rt}>")));
        x.d.secs.push(k);
        x.konst = false;
        x.code = format!("{{ let (s_, t_, g_) = ({}, {}, {}); let i_ = &g.i; self.{s}.eval(&g.cx, s_, t_, g_, |c_| W::new(c_, i_.clone()), |w_, b_| w_.unit{k}(b_)).unwrap_or({none}) }}", sym.code, tf.code, gaps.code);
        Ok(x)
    }
    /// A function that is not called: looks at the names only.
    fn names(&mut self, name: &str, params: &[Param], body: &[St]) -> R<()> {
        let mut own: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        let mut used = vec![];
        each(body, &mut |e| match &e.e { Ex::Call(c, ..) => if let Some(n) = dotted(c) { used.push((n, true, e.line)) }, Ex::Name(n) => used.push((n.clone(), false, e.line)), _ => {} },
            &mut |s| match &s.k { Sk::Decl { name, .. } => { own.insert(name.clone()); } Sk::Tuple { names, .. } | Sk::ForIn { names, .. } => own.extend(names.iter().cloned()), Sk::For { var, .. } => { own.insert(var.clone()); } _ => {} });
        for (n, call, line) in used {
            let r = n.split('.').next().unwrap_or("").to_string();
            let known = own.contains(&r) || self.find(&r).is_some() || self.defs.contains_key(&n) || self.types.contains_key(&r) || self.enums.contains_key(&r) || FNS.contains_key(n.as_str()) || ORDERS.contains_key(n.as_str()) || VARS.contains_key(n.as_str()) || table::known_unsupported(&n).is_some()
                || table::DRAW_NS.contains(&r.as_str()) || table::DRAW_FN.contains(&n.as_str()) || table::PLOTS.contains(&n.as_str()) || table::SCALARS.contains(&n.as_str()) || ["true", "false", "na", "input", "array", "map", "matrix", "str", "math", "ta", "request", "barstate", "syminfo", "strategy", "timeframe", "ticker", "session", "runtime", "barmerge", "currency", "order", "indicator"].contains(&r.as_str()) && (!call || n.starts_with("array.new") || ["na", "math.max", "math.min", "math.avg", "array.from", "map.new", "request.security", "runtime.error"].contains(&n.as_str()) || r == "map" || r == "input");
            if !known { return Err(Fail::new(line, format!("unknown name {n} (inside the unused function {name})"))) }
        }
        Ok(())
    }
}
/// A name that is a reserved word in Rust.
pub fn safe(n: &str) -> String { const K: [&str; 32] = ["as", "async", "await", "box", "const", "crate", "do", "dyn", "enum", "extern", "final", "fn", "gen", "impl", "let", "loop", "macro", "match", "mod", "move", "mut", "priv", "pub", "ref", "self", "static", "struct", "super", "trait", "type", "use", "where"]; if K.contains(&n) || n == "_" { format!("{n}_") } else { n.into() } }
/// An na constant is NAN where a number is wanted.
fn num(e: &Exp) -> String { if e.code == "Na::na()" && e.ty.num() { "NAN".into() } else { e.code.clone() } }
/// The place is not copied when a method is called.
fn bare(c: &str) -> &str { c.strip_suffix(".clone()").unwrap_or(c) }
pub fn rust(t: &Ty, funs: &[Fun]) -> String {
    match t {
        Bool => "bool".into(), Na | Int | Float => "f64".into(), Str | Enum(_) => "S".into(), Arr(a) => format!("Arr<{}>", rust(a, funs)), Map(k, a) => format!("Map<{}, {}>", rust(k, funs), rust(a, funs)),
        Obj(k) => format!("Obj<T{k}>"), Tup(v) => format!("({},)", v.iter().map(|t| rust(t, funs)).collect::<Vec<_>>().join(", ")), Void | No => "()".into(),
    }
}
