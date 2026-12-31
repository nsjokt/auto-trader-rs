//! at-web serve --root <folder> [--port 8000] [--bind 127.0.0.1] [--md http://marketdata:8090] [--read-only false]
use at_data::httpd::serve;
use at_web::{ctx::Ctx, route};
use std::collections::HashMap;

fn main() {
    if let Err(e) = run() { eprintln!("at-web: {e}"); std::process::exit(1) }
}

fn run() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.first().map(String::as_str) != Some("serve") || a.len() % 2 == 0 { return Err("usage: at-web serve --root <folder> [--port 8000] [--bind 127.0.0.1] [--md address] [--read-only false]".into()) }
    let mut o: HashMap<&str, &str> = HashMap::from([("--port", "8000"), ("--bind", "127.0.0.1"), ("--md", "http://marketdata:8090"), ("--read-only", "true"), ("--root", "")]);
    for p in a[1..].chunks(2) { if o.insert(&p[0], &p[1]).is_none() { return Err(format!("unknown argument {}", p[0])) } }
    let root = std::path::Path::new(o["--root"]).canonicalize().map_err(|e| format!("--root {}: {e}", o["--root"]))?;
    let mut cx = Ctx::new(root, o["--md"].trim_end_matches('/').into());
    cx.read_only = o["--read-only"].parse().map_err(|_| "--read-only is true or false")?;
    if cx.token.is_empty() { eprintln!("CONTROL_TOKEN is empty — the control addresses stay closed") }
    let at = format!("{}:{}", o["--bind"], o["--port"]);
    let l = std::net::TcpListener::bind(&at).map_err(|e| format!("{at}: {e}"))?;
    println!("at-web {at}");
    let app = route::App::new(cx, route::all());
    serve(l, route::limits(), route::body_cap, move |q| app.handle(&q))
}
