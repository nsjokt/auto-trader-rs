//! 주소 표와 나눠 주기. 묶음마다 자기 파일의 ROUTES 만 고친다.
use crate::{ctx::Ctx, guard, read_bars, read_board, read_chart, read_ledger, read_ops, stat, write};
use at_data::httpd::{Limits, Req, Resp};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Mutex;

/// 읽기 · 화면 기억(알림·그림, 토큰 없음) · 제어(토큰).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Grade { Read, Screen, Control }
/// Heavy = 모두 합쳐 동시에 HEAVY_MAX, Solo = 그 주소만 한 번에 하나(겹치면 적힌 코드)·1분에 SOLO_PER_MIN(넘으면 429).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Weight { Light, Heavy, Solo(u16) }
pub const HEAVY_MAX: usize = 4;
pub const SOLO_PER_MIN: usize = 6;

/// path 의 `{이름}` = 조각 하나, 끝의 `{*}` = 나머지 전부. call 의 셋째 = 그 자리에 온 글자들.
pub struct Route { pub method: &'static str, pub path: &'static str, pub grade: Grade, pub weight: Weight, pub call: fn(&Ctx, &Req, &[&str]) -> Resp }
pub const fn get(path: &'static str, weight: Weight, call: fn(&Ctx, &Req, &[&str]) -> Resp) -> Route { Route { method: "GET", path, grade: Grade::Read, weight, call } }

pub fn all() -> Vec<&'static [Route]> { vec![stat::ROUTES, read_ledger::ROUTES, read_ops::ROUTES, read_chart::ROUTES, read_bars::ROUTES, read_board::ROUTES, write::ROUTES] }

/// 시세 서비스가 답 없이 매달리면 시세를 묻는 요청마다 일꾼 하나가 몇 초씩 묶인다. 브라우저 하나는 동시에 여섯까지 잇는다 → 다섯이 한꺼번에 보아도 원장 칸이 답한다.
pub fn limits() -> Limits { Limits { workers: 32, ..Limits::default() } }
/// 본문 상한(바이트). 지표 계산은 봉 20,000개가 들어갈 크기.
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
struct Free<'a>(&'a App, &'static str);      // 함수가 패닉해도 자리를 비운다
impl Drop for Free<'_> { fn drop(&mut self) { if let Some(s) = self.0.solo.lock().unwrap_or_else(|e| e.into_inner()).get_mut(self.1) { s.0 = false } } }
