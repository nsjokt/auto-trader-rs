//! Goes back from the decisions (orders, plot values), picks only the statements they need and writes them in Rust.
//! unit 0 = the body that runs on the chart bars, unit k = a body for one expression of request.security that runs on the bars of that interval (only the statements it needs run again).
use super::lower::{rust, safe, Deps, First, Kind, Low, Stm, BK};
use super::{Fail, Out};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

macro_rules! w { ($o:expr, $($t:tt)*) => { $o.push_str(&format!($($t)*)) } }
macro_rules! wln { ($o:expr, $($t:tt)*) => { { w!($o, $($t)*); $o.push('\n') } } }

enum N { Stm(usize, usize), Eff(usize, usize), Var(usize, usize), Hist(usize, usize), Call(usize, usize) }
#[derive(Clone, Default)]
struct Need { stm: HashSet<(usize, usize)>, eff: HashSet<(usize, usize)>, var: HashSet<(usize, usize)>, hist: HashSet<(usize, usize)>, call: HashSet<(usize, usize)>, fails: Vec<Fail> }
struct Index { sets: HashMap<usize, Vec<usize>>, effects: HashMap<usize, Vec<usize>>, muts: HashMap<usize, Vec<usize>>, local: HashMap<usize, usize>, calls: HashMap<usize, Vec<usize>>, breaks: HashMap<usize, Vec<usize>> }

impl Index {
    fn new(l: &Low) -> Index {
        let mut x = Index { sets: HashMap::new(), effects: HashMap::new(), muts: HashMap::new(), local: HashMap::new(), calls: HashMap::new(), breaks: HashMap::new() };
        for (id, i) in l.infos.iter().enumerate() {
            for v in &i.writes { x.sets.entry(*v).or_default().push(id) }
            for v in &i.d.writes { x.effects.entry(*v).or_default().push(id) }
            if let Some(p) = i.of_loop { x.breaks.entry(p).or_default().push(id) }
        }
        for (v, id) in &l.muts { x.muts.entry(l.group(*v)).or_default().push(*id) }
        let mut owners: HashMap<usize, HashSet<usize>> = HashMap::new();
        for (v, y) in l.vars.iter().enumerate() { owners.entry(l.group(v)).or_default().insert(y.owner); }
        x.local = owners.into_iter().filter_map(|(g, o)| match o.into_iter().collect::<Vec<_>>()[..] { [o] => Some((g, o)), _ => None }).collect();      // an array seen from one place only → its owner
        for (c, y) in l.calls.iter().enumerate() { x.calls.entry(y.fun).or_default().push(c) }
        x
    }
}
impl Need {
    fn deps(&mut self, l: &Low, u: usize, d: &Deps, q: &mut Vec<N>) {
        if let Some(b) = &d.bad { if !self.fails.contains(b) { self.fails.push(b.clone()) } }
        q.extend(d.reads.iter().map(|v| N::Var(u, *v)));
        q.extend(d.hist.iter().map(|v| N::Hist(u, *v)));
        q.extend(d.calls.iter().map(|c| N::Call(u, *c)));
        q.extend(d.secs.iter().map(|k| N::Stm(*k, l.secs[k - 1].0)));
    }
    fn run(&mut self, l: &Low, x: &Index, mut q: Vec<N>) {
        loop {
            while let Some(n) = q.pop() {
                match n {
                    N::Stm(u, id) => {
                        if !self.stm.insert((u, id)) { continue }
                        let i = &l.infos[id];
                        self.deps(l, u, &i.d, &mut q);
                        if let Some(p) = i.parent { q.push(N::Stm(u, p)) }
                        for b in x.breaks.get(&id).into_iter().flatten() { q.push(N::Stm(u, *b)) }
                    }
                    // a statement needed for its effect — inside a function, every statement that calls the function too
                    N::Eff(u, id) => {
                        if !self.eff.insert((u, id)) { continue }
                        q.push(N::Stm(u, id));
                        let f = l.infos[id].owner;
                        if f == 0 { continue }
                        for c in x.calls.get(&f).into_iter().flatten() {
                            let y = &l.calls[*c];
                            if y.lost { self.fails.push(Fail::new(l.infos[y.stm].line, "a function called inside the arguments of a dropped drawing changes the decision")) }
                            if let Some((o, p)) = y.within { q.push(N::Var(u, l.funs[l.calls[o].fun].params[p])) }
                            q.push(N::Call(u, *c));
                            q.push(N::Eff(u, y.stm));
                        }
                    }
                    N::Var(u, v) => {
                        if !self.var.insert((u, v)) { continue }
                        if v == BK && u != 0 { self.fails.push(Fail::new(l.infos[l.secs[u - 1].0].line, "request.security looks at the position or the orders")) }
                        for s in x.sets.get(&v).into_iter().flatten() { q.push(N::Stm(u, *s)) }
                        for s in x.effects.get(&v).into_iter().flatten() { q.push(N::Eff(u, *s)) }
                        let g = l.group(v);
                        for s in x.muts.get(&g).into_iter().flatten() { q.push(if x.local.get(&g) == Some(&l.infos[*s].owner) { N::Stm(u, *s) } else { N::Eff(u, *s) }) }
                        if let Some(f) = l.vars[v].param {
                            let p = l.funs[f].params.iter().position(|y| *y == v).expect("argument");
                            for c in x.calls.get(&f).into_iter().flatten() { if self.call.contains(&(u, *c)) { if let Some(a) = &l.calls[*c].args[p] { self.deps(l, u, &a.d, &mut q) } } }
                        }
                    }
                    N::Hist(u, v) => { self.hist.insert((u, v)); q.push(N::Var(u, v)) }
                    N::Call(u, c) => {
                        if !self.call.insert((u, c)) { continue }
                        let y = &l.calls[c];
                        let f = &l.funs[y.fun];
                        if let (true, Some(r)) = (y.used, f.ret) { q.push(N::Var(u, r)) }
                        for (p, a) in y.args.iter().enumerate() { if let (true, Some(a)) = (self.var.contains(&(u, f.params[p])), a) { self.deps(l, u, &a.d, &mut q) } }
                    }
                }
            }
            // a function exists once: whichever unit uses the statement, every unit that calls the function provides what the statement needs
            let mut by: HashMap<usize, BTreeSet<usize>> = HashMap::new();
            for (u, c) in &self.call { by.entry(l.calls[*c].fun).or_default().insert(*u); }
            let units = |f: usize| by.get(&f).into_iter().flatten().copied();
            for (_, id) in &self.stm { let f = l.infos[*id].owner; if f != 0 { q.extend(units(f).filter(|u| !self.stm.contains(&(*u, *id))).map(|u| N::Stm(u, *id))) } }
            for (_, v) in &self.var { let f = l.vars[*v].owner; if f != 0 { q.extend(units(f).filter(|u| !self.var.contains(&(*u, *v))).map(|u| N::Var(u, *v))) } }
            for (_, v) in &self.hist { let f = l.vars[*v].owner; if f != 0 { q.extend(units(f).filter(|u| !self.hist.contains(&(*u, *v))).map(|u| N::Hist(u, *v))) } }
            if q.is_empty() { return }
        }
    }
}

struct Gen<'a> { l: &'a Low, stm: HashSet<usize>, var: HashSet<usize>, hist: HashSet<usize>, need: &'a Need, plots: Vec<usize>, g: BTreeMap<String, String>, state: BTreeMap<usize, BTreeMap<String, String>>, todo: Vec<usize>, seen: HashSet<usize> }
impl Gen<'_> {
    fn on(&self, unit: usize, owner: usize, id: usize) -> bool { if owner == 0 { self.need.stm.contains(&(unit, id)) } else { self.stm.contains(&id) } }
    fn past(&self, unit: usize, owner: usize, v: usize) -> bool { if owner == 0 { self.need.hist.contains(&(unit, v)) } else { self.hist.contains(&v) } }
    /// Puts what lives as a field into that struct.
    fn field(&mut self, owner: usize, place: &str, ty: String) { if let Some(n) = place.strip_prefix("g.") { self.g.insert(n.into(), ty); } else if let Some(n) = place.strip_prefix("self.") { self.state.entry(owner).or_default().insert(n.into(), ty); } }
    fn exp(&mut self, owner: usize, e: &super::lower::Exp) -> String {
        for (n, t) in &e.d.state { self.state.entry(owner).or_default().insert(n.clone(), t.clone()); }
        let (mut out, mut rest) = (String::new(), e.code.as_str());
        while let Some((a, b)) = rest.split_once('\u{1}') {
            let (k, b) = b.split_once('\u{2}').expect("slot");
            out += a;
            out += &self.site(owner, k.parse().expect("slot"));
            rest = b;
        }
        out + rest
    }
    fn site(&mut self, owner: usize, c: usize) -> String {
        let l = self.l;
        let y = &l.calls[c];
        let f = &l.funs[y.fun];
        let mut args = vec![];
        for (p, a) in y.args.iter().enumerate() { if self.var.contains(&f.params[p]) { let a = a.as_ref().expect("the arguments are filled"); args.push((f.params[p], self.exp(owner, a))) } }
        if f.obj { return format!("Obj::new(T{} {{ {} }})", y.fun, args.iter().map(|(v, a)| format!("{}: {a}", safe(&l.vars[*v].name))).collect::<Vec<_>>().join(", ")) }
        if self.seen.insert(y.fun) { self.todo.push(y.fun) }
        self.state.entry(owner).or_default().insert(format!("c{c}"), format!("F{}", y.fun));
        let mut s = String::from("{ ");
        for (i, (v, a)) in args.iter().enumerate() { w!(s, "let p{i}_: {} = {a}; ", rust(&l.vars[*v].ty, &l.funs)); }      // writing to a String does not fail
        // written in a statement that always runs, it counts the bars that did not take the branch as well
        if f.looks && y.plain && (y.lazy || owner != 0) { w!(s, "self.c{c}.seen.all = {}; ", if y.lazy { "true" } else { "self.seen.all" }); }
        s + &format!("self.c{c}.call(g{}) }}", (0..args.len()).map(|i| format!(", p{i}_")).collect::<String>())
    }
    fn block(&mut self, o: &mut String, unit: usize, owner: usize, b: &[Stm], ind: usize) {
        let mut puts = vec![];
        for s in b.iter().filter(|s| self.on(unit, owner, s.id)).collect::<Vec<_>>() {
            self.one(o, unit, owner, s, ind);
            match &s.k { Kind::Set(v, _, First::Let | First::Keep) => puts.push(*v), Kind::Pull(v, _, true) => puts.extend(v.iter().flatten()), _ => {} }
        }
        self.puts(o, unit, owner, &puts, ind);
    }
    fn puts(&mut self, o: &mut String, unit: usize, owner: usize, v: &[usize], ind: usize) {
        for v in v { if self.past(unit, owner, *v) { let x = &self.l.vars[*v]; wln!(o, "{}{}.put(g.cx.bar_index, {});", "    ".repeat(ind), x.h, x.place); self.field(owner, &x.h, format!("Ser<{}>", rust(&x.ty, &self.l.funs))) } }
    }
    fn one(&mut self, o: &mut String, unit: usize, owner: usize, s: &Stm, ind: usize) {
        let l = self.l;
        let p = "    ".repeat(ind);
        let ty = |v: usize| rust(&l.vars[v].ty, &l.funs);
        let t = match &s.k {
            Kind::Set(v, e, first) => {
                let c = self.exp(owner, e);
                let at = l.vars[*v].place.clone();
                // a statement needed only for what it does (taking out of an array and the like), nobody looks at its value
                let read = if owner == 0 { self.need.var.contains(&(unit, *v)) } else { self.var.contains(v) };
                if !read && *first != First::Keep { wln!(o, "{p}let _: {} = {c};", ty(*v)); return }
                self.field(owner, &at, ty(*v));
                match first {
                    First::Let if !at.contains('.') => format!("let mut {at}: {} = {c};", ty(*v)),
                    First::Keep => { self.field(owner, &format!("{at}_on"), "bool".into()); format!("if !{at}_on {{ {at}_on = true; {at} = {c}; }}") }
                    _ => format!("{at} = {c};"),
                }
            }
            Kind::Pull(vs, e, _) => {
                let mut s = format!("let t_ = {};", self.exp(owner, e));
                for (i, v) in vs.iter().enumerate().filter_map(|(i, v)| v.map(|v| (i, v))) {
                    let any = if owner == 0 { self.need.var.contains(&(unit, v)) } else { self.var.contains(&v) };
                    if !any { continue }
                    let at = l.vars[v].place.clone();
                    self.field(owner, &at, ty(v));
                    w!(s, " {}{at}{} = t_.{i};", if at.contains('.') { "" } else { "let mut " }, if at.contains('.') { String::new() } else { format!(": {}", ty(v)) });
                }
                s
            }
            Kind::Do(e) => format!("{};", self.exp(owner, e)),
            Kind::If(c, a, b) => {
                wln!(o, "{p}if {} {{", self.exp(owner, c));
                self.block(o, unit, owner, a, ind + 1);
                if b.iter().any(|s| self.on(unit, owner, s.id)) { wln!(o, "{p}}} else {{"); self.block(o, unit, owner, b, ind + 1) }
                "}".into()
            }
            Kind::For(v, a, b, by, body) => {
                let (a, bc, by) = (self.exp(owner, a), self.exp(owner, b), self.exp(owner, by));
                let v = &l.vars[*v].place;
                // v6 looks at the end value anew on every round
                if l.version >= 6 && !b.konst && !bc.contains("self.") { wln!(o, "{p}let mut f_ = For::new({a}, {bc}, {by});\n{p}while let Some({v}) = {{ let b_ = {bc}; f_.next(b_) }} {{"); }
                else { wln!(o, "{p}for {v} in pine_range({a}, {bc}, {by}) {{"); }
                self.block(o, unit, owner, body, ind + 1);
                "}".into()
            }
            Kind::In(v, e, body) => {
                let c = self.exp(owner, e);
                let n = |k: usize| &l.vars[v[k]].place;
                match (&e.ty, v.len()) {
                    (super::lower::Ty::Map(..), _) => wln!(o, "{p}let m_ = {c};\n{p}for k_ in m_.keys().vec() {{ let {} = m_.get(k_.clone()); let {} = k_;", n(1), n(0)),
                    (_, 1) => wln!(o, "{p}for {} in {c}.vec() {{", n(0)),
                    _ => wln!(o, "{p}for (i_, {}) in {c}.vec().into_iter().enumerate() {{ let {} = i_ as f64;", n(1), n(0)),
                };
                self.block(o, unit, owner, body, ind + 1);
                "}".into()
            }
            Kind::While(c, body) => { wln!(o, "{p}while {} {{", self.exp(owner, c)); self.block(o, unit, owner, body, ind + 1); "}".into() }
            Kind::Break => "break;".into(),
            Kind::Continue => "continue;".into(),
            Kind::Plot(k, e) => { let i = self.plots.iter().position(|x| x == k).expect("the chosen plot"); format!("out[{i}] = {};", self.exp(owner, e)) }
            Kind::Sec(e) => format!("r_ = Some({});", self.exp(owner, e)),
        };
        wln!(o, "{p}{t}");
    }
}

pub fn emit(l: Low, origin: &str) -> Result<Out, Vec<Fail>> {
    let x = Index::new(&l);
    let mut need = Need::default();
    let orders = x.effects.contains_key(&BK);
    if orders { need.run(&l, &x, vec![N::Var(0, BK)]) }
    let done = |mut f: Vec<Fail>| { f.sort_by_key(|f| f.line); f.dedup(); Err(f) };
    if !need.fails.is_empty() { return done(need.fails) }
    let (mut plots, mut dropped, mut why) = (vec![], vec![], vec![]);
    for (k, (t, id)) in l.plots.iter().enumerate() {
        let mut n = need.clone();
        n.run(&l, &x, vec![N::Eff(0, *id)]);
        if n.fails.is_empty() { need = n; plots.push(k) } else { let f = &n.fails[0]; dropped.push(format!("plot {t:?} (line {}) — {f}", l.infos[*id].line)); why.extend(n.fails) }
    }
    if !orders && plots.is_empty() { return if why.is_empty() { Err(vec![Fail::new(1, "neither orders nor a plot value")]) } else { done(why) } }

    let mut gen = Gen { l: &l, stm: need.stm.iter().map(|x| x.1).collect(), var: need.var.iter().map(|x| x.1).collect(), hist: need.hist.iter().map(|x| x.1).collect(), need: &need, plots: plots.clone(), g: BTreeMap::new(), state: BTreeMap::new(), todo: vec![], seen: HashSet::new() };
    let units: BTreeSet<usize> = need.stm.iter().map(|x| x.0).chain([0]).collect();
    let mut main = String::new();
    for u in &units {
        let mut b = String::new();
        gen.block(&mut b, *u, 0, &l.funs[0].body, 2);
        if *u == 0 { w!(main, "    fn unit0(&mut self, g: &mut G, out: &mut [f64]) {{\n{b}    }}\n") } else { w!(main, "    fn unit{u}(&mut self, g: &mut G) -> {} {{\n        let mut r_ = None;\n{b}        r_.expect(\"the expression is evaluated\")\n    }}\n", rust(&l.secs[u - 1].1, &l.funs)) };
    }
    let mut funs = BTreeMap::new();
    while let Some(f) = gen.todo.pop() {
        let y = &l.funs[f];
        let mut b = String::new();
        gen.block(&mut b, 0, f, &y.body, 2);
        gen.puts(&mut b, 0, f, &y.params, 2);
        if y.looks { b = format!("        self.seen.enter(g.cx.bar_index);\n{b}"); gen.state.entry(f).or_default().insert("seen".into(), "Seen".into()); }
        let args: String = y.params.iter().filter(|v| gen.var.contains(v)).map(|v| format!(", mut {}: {}", l.vars[*v].place, rust(&l.vars[*v].ty, &l.funs))).collect();
        let ret = y.ret.filter(|r| gen.var.contains(r));
        let (t, r) = ret.map_or((String::new(), String::new()), |r| (format!(" -> {}", rust(&l.vars[r].ty, &l.funs)), format!("        {}\n", l.vars[r].place)));
        funs.insert(f, format!("/// {}\nimpl F{f} {{\n    fn call(&mut self, g: &mut G{args}){t} {{\n{b}{r}    }}\n}}\n", y.name));
    }

    // what was dropped
    let mut by: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
    for (n, line) in &l.drops { by.entry(n).or_default().insert(*line); }
    for (n, v) in by { let v: Vec<String> = v.into_iter().map(|x| x.to_string()).collect(); dropped.push(format!("{n} (line {})", v.join(", "))) }
    dropped.extend(l.notes.iter().cloned());

    let mut o = String::new();
    wln!(o, "// Generated — `at-pine convert {}` (Pine v{}). Do not edit: change the source and convert it again.", origin.replace(char::is_control, " "), l.version);
    for d in &dropped { wln!(o, "// dropped or fixed: {}", d.replace(['\n', '\r'], " ")); }
    o += "#![allow(unused, non_snake_case, non_camel_case_types, unreachable_code, while_true, clippy::all)]\nuse at_pine::broker::{Broker, Conf, Fee, Size};\nuse at_pine::{rt::*, ta};\nuse std::rc::Rc;\n\n#[derive(Clone, Debug)]\npub struct Inputs {";
    for i in &l.inputs { w!(o, " pub {}: {},", safe(&i.name), i.ty); }
    o += " }\nimpl Default for Inputs { fn default() -> Self { Inputs {";
    for i in &l.inputs { w!(o, " {}: {},", safe(&i.name), i.def); }
    o += " } } }\nimpl Inputs {\n    pub fn set(&mut self, k: &str, v: &str) -> Result<(), String> {\n        match k {\n";
    for i in &l.inputs { wln!(o, "            {:?} => self.{} = parse_{}(k, v)?,", i.name, safe(&i.name), i.ty); }
    o += "            _ => return Err(format!(\"unknown input {k}\")),\n        }\n        Ok(())\n    }\n}\n";
    for (k, f) in l.funs.iter().enumerate().filter(|f| f.1.obj) {
        wln!(o, "/// {}\n#[derive(Clone)]\nstruct T{k} {{ {} }}", f.name, f.params.iter().filter(|v| gen.var.contains(v)).map(|v| format!("{}: {}", safe(&l.vars[*v].name), rust(&l.vars[*v].ty, &l.funs))).collect::<Vec<_>>().join(", "));
    }
    wln!(o, "struct G {{ cx: Cx, i: Inputs, bk: Broker, {} }}", gen.g.iter().map(|(n, t)| format!("{n}: {t}")).collect::<Vec<_>>().join(", "));
    let init = |t: &str| if t.starts_with("Ser<") || t == "bool" { "Default::default()" } else { "Na::na()" };
    for (f, body) in &funs { wln!(o, "#[derive(Default)]\nstruct F{f} {{ {} }}\n{body}", gen.state.get(f).into_iter().flatten().map(|(n, t)| format!("{n}: {t}")).collect::<Vec<_>>().join(", ")); }
    w!(o, "#[derive(Default)]\nstruct M {{ {} }}\nimpl M {{\n{main}}}\n", gen.state.get(&0).into_iter().flatten().map(|(n, t)| format!("{n}: {t}")).collect::<Vec<_>>().join(", "));
    wln!(o, "struct W {{ g: G, m: M }}\nimpl W {{\n    fn new(cx: Cx, i: Inputs) -> W {{\n        let bk = Broker::new({});\n        W {{ g: G {{ cx, i, bk, {} }}, m: M::default() }}\n    }}", conf(&l), gen.g.iter().map(|(n, t)| format!("{n}: {}", init(t))).collect::<Vec<_>>().join(", "));
    for u in units.iter().filter(|u| **u > 0) { wln!(o, "    fn unit{u}(&mut self, b: Bar) -> {} {{ self.g.cx.next(b); self.m.unit{u}(&mut self.g) }}", rust(&l.secs[u - 1].1, &l.funs)); }
    let names: Vec<String> = plots.iter().map(|k| l.plots[*k].0.clone()).collect();
    w!(o, "}}\npub const PLOTS: [S; {}] = {names:?};\npub const STRATEGY: bool = {};\npub struct Pine(W);\nimpl Pine {{ pub fn new(sym: Sym, tf: &str, feed: Rc<dyn Feed>, i: Inputs) -> Pine {{ Pine(W::new(Cx::new(sym, tf, feed), i)) }} }}\nimpl Script for Pine {{\n    fn plots(&self) -> &'static [S] {{ &PLOTS }}\n    fn bar(&mut self, b: Bar, out: &mut Vec<f64>) {{\n        let w = &mut self.0;\n        w.g.cx.next(b);\n        w.g.bk.on_bar(b, w.g.cx.bar_index);\n        let mut row = [NAN; {}];\n        w.m.unit0(&mut w.g, &mut row);\n        w.g.bk.after();\n        out.extend(row);\n    }}\n    fn broker(&self) -> &Broker {{ &self.0.g.bk }}\n", names.len(), orders, names.len());
    if let Some(l) = &l.watch {
        // only those that are in the code, and not the ones asked on the bars of another interval only
        let own = o.split("    fn unit").enumerate().filter(|(i, x)| *i == 0 || x.starts_with("0(")).map(|x| x.1).collect::<String>();
        let l: Vec<_> = l.iter().enumerate().filter(|(k, _)| own.contains(&format!("g.cx.saw({k}, "))).map(|(k, (line, name, text))| (k, *line, name.as_str(), text.as_str())).collect();
        wln!(o, "    fn watched(&self) -> Vec<Asked> {{ let w: [(usize, u32, S, S); {}] = {l:?}; w.iter().map(|w| Asked {{ line: w.1, name: w.2, text: w.3, n: self.0.g.cx.asked(w.0) }}).collect() }}", l.len());
    }
    o += "}\n";
    Ok(Out { code: o, version: l.version, strategy: orders, plots: names, dropped, inputs: l.inputs.into_iter().map(|i| (i.name, i.ty, i.def)).collect() })
}
/// Settings of strategy() — those not written are TradingView's defaults of that version.
fn conf(l: &Low) -> String {
    let v6 = l.version >= 6;
    let get = |k: &str, d: &str| l.conf.iter().rev().find(|c| c.0 == k).map_or(d.to_string(), |c| c.1.clone());
    let word = |k: &str, d: &str| get(k, d).trim_matches('"').to_string();
    let m = if v6 { "100.0" } else { "0.0" };
    let size = match word("default_qty_type", if v6 { "equity" } else { "fixed" }).as_str() { "cash" => "Cash", "equity" => "Equity", _ => "Fixed" };
    let qty = get("default_qty_value", if size == "Equity" && v6 { "100.0" } else { "1.0" });
    let fee = match word("commission_type", "percent").as_str() { "contract" => "Contract", "order" => "Order", _ => "Percent" };
    format!("Conf {{ capital: {}, size: Size::{size}, qty: {qty}, pyramid: {}, fee: Fee::{fee}, fee_value: {}, slip: {}, on_close: {}, margin: [{}, {}], any: {}, v6: {}, tick: cx.sym.mintick, lot: cx.sym.lot, point: cx.sym.point }}",
        get("initial_capital", if v6 { "100000.0" } else { "1000000.0" }), get("pyramiding", "0.0"), get("commission_value", "0.0"), get("slippage", "0.0"), get("process_orders_on_close", "false"), get("margin_long", m), get("margin_short", m), word("close_entries_rule", "FIFO") == "ANY", v6)
}
