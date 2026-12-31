//! The address table and how requests are handed out. Each group changes only ROUTES in its own file.
use crate::{ctx::Ctx, guard, read_bars, read_board, read_chart, read_ledger, read_ops, stat, write};
use at_data::httpd::{Limits, Req, Resp};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;

/// Read · screen memory (alerts, drawings; no token) · control (token).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grade { Read, Screen, Control }
/// Heavy = at most HEAVY_MAX of them all at once; Solo = that address one at a time (the code given when they overlap) and SOLO_PER_MIN a minute (429 beyond).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Weight { Light, Heavy, Solo(u16) }
pub const HEAVY_MAX: usize = 4;
pub const SOLO_PER_MIN: usize = 6;

/// `{name}` in path = one piece, `{*}` at the end = all the rest. The third argument of call = the texts found there.
pub struct Route { pub method: &'static str, pub path: &'static str, pub grade: Grade, pub weight: Weight, pub call: fn(&Ctx, &Req, &[&str]) -> Resp }
pub const fn get(path: &'static str, weight: Weight, call: fn(&Ctx, &Req, &[&str]) -> Resp) -> Route { Route { method: "GET", path, grade: Grade::Read, weight, call } }

pub fn all() -> Vec<&'static [Route]> { vec![stat::ROUTES, read_ledger::ROUTES, read_ops::ROUTES, read_chart::ROUTES, read_bars::ROUTES, read_board::ROUTES, write::ROUTES] }

/// When the quote service hangs without an answer, every request for quotes ties up one worker for seconds. One browser opens up to six at once → the ledger panels answer even with five people watching.
pub fn limits() -> Limits { Limits { workers: 32, ..Limits::default() } }
/// Body limit (bytes). For indicators large enough for 20,000 bars.
pub fn body_cap(_method: &str, path: &str) -> usize {
    match path { "/api/indicators/compute" => 3 << 20, "/api/tv/drawings" => 300 << 10, _ => 64 << 10 }
}

fn fit<'a>(pat: &str, path: &'a str) -> Option<Vec<&'a str>> {
    if let Some(head) = pat.strip_suffix("{*}") { return path.strip_prefix(head).map(|r| vec![r]) }
    if pat.split('/').count() != path.split('/').count() { return None }
    let mut args = vec![];
    for (p, s) in pat.split('/').zip(path.split('/')) {
        if p.starts_with('{') && !s.is_empty() { args.push(s) } else if p != s { return None }
    }
    Some(args)
}

struct Busy<'a>(&'a AtomicUsize);
impl Drop for Busy<'_> { fn drop(&mut self) { self.0.fetch_sub(1, SeqCst); } }

pub struct App { pub cx: Ctx, pub routes: Vec<&'static [Route]>, heavy: AtomicUsize, solo: Mutex<HashMap<&'static str, (bool, Vec<f64>)>> }

impl App {
    pub fn new(cx: Ctx, routes: Vec<&'static [Route]>) -> Self { App { cx, routes, heavy: AtomicUsize::new(0), solo: Mutex::default() } }

    pub fn handle(&self, q: &Req) -> Resp {
        if let Err(r) = guard::check(q) { return r }
        let method = if q.method == "HEAD" { "GET" } else { q.method.as_str() };
        let mut here = self.routes.iter().copied().flatten().filter_map(|r| Some((r, fit(r.path, &q.path)?))).peekable();
        if here.peek().is_none() { return Resp::error(404, "no such address") }
        let Some((r, args)) = here.find(|x| x.0.method == method) else { return Resp::error(405, "no such method") };
        if r.grade != Grade::Read && self.cx.read_only { return Resp::error(503, "switching over — this server only reads") }
        if r.grade == Grade::Control { if let Err(x) = guard::token(q, &self.cx.token) { return x } }
        match r.weight {
            Weight::Light => (r.call)(&self.cx, q, &args),
            Weight::Heavy => {
                let _busy = Busy(&self.heavy);
                if self.heavy.fetch_add(1, SeqCst) >= HEAVY_MAX { return Resp::error(503, "too many heavy queries waiting — again in a moment") }
                (r.call)(&self.cx, q, &args)
            }
            Weight::Solo(busy) => {
                let now = self.cx.now();
                {
                    let mut all = self.solo.lock().unwrap_or_else(|e| e.into_inner());
                    let s = all.entry(r.path).or_default();
                    s.1.retain(|t| now - t < 60.0);
                    if s.0 { return Resp::error(busy, "the one before is still running") }
                    if s.1.len() >= SOLO_PER_MIN { return Resp::error(429, "at most six times a minute — again in a moment") }
                    *s = (true, [&s.1[..], &[now]].concat());
                }
                let _free = Free(self, r.path);
                (r.call)(&self.cx, q, &args)
            }
        }
    }
}
struct Free<'a>(&'a App, &'static str);      // frees the place even when the function panics
impl Drop for Free<'_> { fn drop(&mut self) { if let Some(s) = self.0.solo.lock().unwrap_or_else(|e| e.into_inner()).get_mut(self.1) { s.0 = false } } }
