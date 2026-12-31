//! Static files: the built screens (/app), chart modules, the settlement page and its files.
use crate::ctx::{name, Ctx};
use crate::route::{get, Route, Weight::Light};
use at_data::httpd::{Body, Req, Resp};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// A person opens this address from the menu: a new copy has no settlement, which is no fault.
const NO_SETTLEMENT: &str = r#"<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width"><title>Settlement</title>
<body style="margin:0;padding:48px 24px;background:#131722;color:#d1d4dc;font:15px/1.6 system-ui,sans-serif"><h1 style="font-size:22px">No settlement yet</h1>
<p>A settlement replays the strategies over past prices. <code>at-ops settle</code> makes one, and it shows up here.</p><p><a style="color:#5b9cf6" target="_top" href="/app/">Back to Home</a></p></body></html>"#;

pub const ROUTES: &[Route] = &[
    get("/", Light, |_, _, _| Resp { status: 307, headers: vec![("Location", "/app/engines".into())], body: Body::Bytes(vec![]) }),
    get("/app", Light, app), get("/app/{*}", Light, app),
    get("/chart_view.js", Light, chart_view),
    get("/settlement", Light, |cx, q, _| {
        let r = file(q, cx.root.join("reports/settlement.html"), "no-cache, no-store, must-revalidate");
        if r.status == 404 { Resp { status: 404, headers: vec![("Content-Type", "text/html; charset=utf-8".into())], body: Body::Bytes(NO_SETTLEMENT.into()) } } else { r }
    }),
    get("/settlement/{day}/{file}", Light, |cx, q, a| match safe_join(&cx.root.join("reports/settlement"), &a.join("/")).filter(|_| a[1].ends_with(".png") || a[1].ends_with(".csv")) {
        Some(p) => file(q, p, "no-cache"),
        None => Resp::error(404, "none"),
    }),
];

/// Only ordinary files inside the root. Pieces that start with a dot (.. included) and links leading outside are refused. rel is already decoded once — it is not decoded again here.
pub fn safe_join(base: &Path, rel: &str) -> Option<PathBuf> {
    if rel.split('/').any(|s| s.starts_with('.')) { return None }
    let p = base.join(rel).canonicalize().ok()?;
    (p.starts_with(base.canonicalize().ok()?) && p.is_file()).then_some(p)
}

fn kind(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8", "js" => "text/javascript; charset=utf-8", "css" => "text/css; charset=utf-8", "json" | "map" => "application/json", "svg" => "image/svg+xml",
        "png" => "image/png", "ico" => "image/x-icon", "csv" => "text/csv; charset=utf-8", "txt" => "text/plain; charset=utf-8", "woff2" => "font/woff2", _ => "application/octet-stream",
    }
}

fn file(q: &Req, p: PathBuf, cache: &str) -> Resp {
    let mut headers = vec![("Content-Type", kind(&p).to_string()), ("Cache-Control", cache.into())];
    let mut gz = p.clone().into_os_string();
    gz.push(".gz");      // compressed beforehand when the image was made
    let mut p = p;
    if Path::new(&gz).symlink_metadata().is_ok_and(|m| m.is_file()) {      // a link may point outside the folder
        headers.push(("Vary", "Accept-Encoding".into()));
        if q.header("accept-encoding").is_some_and(|a| a.split(',').any(|e| e.trim() == "gzip")) { headers.push(("Content-Encoding", "gzip".into())); p = gz.into() }
    }
    match std::fs::metadata(&p) { Ok(m) if m.is_file() => Resp { status: 200, headers, body: Body::File(p, m.len()) }, _ => Resp::error(404, "none") }
}

fn app(cx: &Ctx, q: &Req, a: &[&str]) -> Resp {
    let (dist, rel) = (cx.root.join("webapp/dist"), a.first().copied().unwrap_or(""));
    let index = dist.join("index.html");
    if !index.is_file() { return Resp::error(503, "the screen is not built yet (no webapp/dist)") }
    match (safe_join(&dist, rel), rel.starts_with("assets/")) {
        (Some(p), true) => file(q, p, "public, max-age=31536000, immutable"),      // the name holds a hash of the contents
        (None, true) => Resp::error(404, "none"),      // with index.html an old screen looking for its files would read text as code
        (Some(p), false) => file(q, p, "no-cache"),
        (None, false) => file(q, index, "no-cache"),      // addresses inside the screens (/app/board and so on)
    }
}

/// The table of drawing tools + the chart drawing, joined at one address.
fn chart_view(cx: &Ctx, q: &Req, _: &[&str]) -> Resp {
    let mut parts = vec![];
    for f in ["chart_tools.js", "chart_view.js"].map(|f| cx.root.join("dashboard").join(f)) {
        match (std::fs::read(&f), f.metadata().and_then(|m| m.modified())) { (Ok(b), Ok(t)) => parts.push((b, t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()))), _ => { eprintln!("no {}", name(&f)); return Resp::error(404, "none") } }
    }
    let tag = format!("\"{}-{}\"", parts.iter().map(|p| p.0.len().to_string()).collect::<Vec<_>>().join("-"), parts.iter().map(|p| p.1).max().unwrap_or(0));
    let same = q.header("if-none-match") == Some(&tag);
    let headers = vec![("Content-Type", "text/javascript; charset=utf-8".into()), ("Cache-Control", "no-cache".into()), ("ETag", tag)];
    if same { return Resp { status: 304, headers, body: Body::Bytes(vec![]) } }
    Resp { status: 200, headers, body: Body::Bytes([&parts[0].0[..], b"\n;\n", &parts[1].0[..]].concat()) }
}
