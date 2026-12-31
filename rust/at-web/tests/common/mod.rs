#![allow(dead_code)]
use at_data::httpd::{Body, Req, Resp};
use at_web::ctx::Ctx;
use at_web::route::{all, App};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// A temp folder removed at the end.
pub struct Tmp(pub PathBuf);
impl Tmp {
    pub fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("at-web-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&p).unwrap();
        Tmp(p.canonicalize().unwrap())
    }
    pub fn put(&self, rel: &str, text: impl AsRef<[u8]>) { let p = self.0.join(rel); std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, text).unwrap(); }
    /// Contents of every file in the folder.
    pub fn all(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(d: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) { for e in std::fs::read_dir(d).unwrap().flatten() { let p = e.path(); if p.is_dir() { walk(&p, out) } else { out.insert(p.clone(), std::fs::read(&p).unwrap()); } } }
        let mut out = BTreeMap::new();
        walk(&self.0, &mut out);
        out
    }
}
impl Drop for Tmp { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

/// A server with everything outside dead and the clock stopped.
pub const NOW: f64 = 1_798_200_000.0;      // 2026-12-25T12:00:00
pub fn ctx(root: &Path) -> Ctx {
    let mut c = Ctx::new(root.into(), "http://md".into());
    c.now = Box::new(|| NOW);
    c.up = || None;
    c.web = Box::new(|_, _| Err("no answer".into()));
    c.token = "t0ken".into();
    c.fred_key = String::new();
    c.read_only = false;
    c.model = String::new();
    c
}
pub fn app(root: &Path) -> App { App::new(ctx(root), all()) }

/// "GET /a/b?x=1" + headers. Host is dashboard:8000 unless given.
pub fn req(line: &str, head: &[(&str, &str)]) -> Req {
    let (method, target) = line.split_once(' ').unwrap();
    let (path, args) = target.split_once('?').unwrap_or((target, ""));
    let mut headers: Vec<(String, String)> = head.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    if !head.iter().any(|h| h.0 == "host") { headers.push(("host".into(), "dashboard:8000".into())) }
    let query = args.split('&').filter(|a| !a.is_empty()).map(|a| a.split_once('=').unwrap_or((a, ""))).map(|(k, v)| (k.into(), v.into())).collect();
    Req { method: method.into(), path: path.into(), query, headers, body: vec![], peer: [127, 0, 0, 1].into() }
}
pub fn bytes(r: &Resp) -> Vec<u8> {
    match &r.body { Body::Bytes(b) => b.clone(), Body::File(p, n) => { let mut b = vec![]; std::fs::File::open(p).unwrap().read_to_end(&mut b).unwrap(); assert_eq!(b.len() as u64, *n); b } }
}
pub fn text(r: &Resp) -> String { String::from_utf8_lossy(&bytes(r)).into() }
pub fn val(r: &Resp) -> Value { serde_json::from_slice(&bytes(r)).unwrap() }
pub fn head<'a>(r: &'a Resp, k: &str) -> Option<&'a str> { r.headers.iter().find(|h| h.0 == k).map(|h| h.1.as_str()) }
/// The hand-made operating folder runs the private strategies' engines, so it exists with the private part only (the public copy drops it and the tests that use it).
#[cfg(private)]
pub mod world;
