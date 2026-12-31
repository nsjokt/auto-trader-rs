//! The gate — every request passes it before any address function is called.
use at_data::httpd::{Req, Resp};

/// Did the request come under our own name: inside the Mac (127.0.0.1, localhost), the short names of the container and Tailscale, *.ts.net.
/// A foreign name with a dot may be a page that pointed its DNS at us — Origin and Host are then equal and would pass the origin check.
pub fn our_name(host: &str) -> bool {
    let (name, port) = match host.strip_prefix('[') {
        Some(r) => match r.split_once(']') { Some((n, p)) => (n, p.strip_prefix(':').or(p.is_empty().then_some(""))), None => return false },
        None => { let (n, p) = host.split_once(':').unwrap_or((host, "")); (n, Some(p)) }
    };
    let name = name.to_ascii_lowercase();
    port.is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit())) && !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        && (name == "127.0.0.1" || name.ends_with(".ts.net") || !name.contains('.'))
}

pub fn check(q: &Req) -> Result<(), Resp> {
    let Some(host) = q.header("host") else { return Err(Resp::error(400, "no Host")) };
    let via = q.header("x-forwarded-host");      // Tailscale's proxy changes Host to 127.0.0.1 and writes the original name here
    if ![Some(host), via].into_iter().flatten().all(our_name) { return Err(Resp::error(421, "unknown host")) }
    if q.header("sec-fetch-site") == Some("cross-site") && q.header("sec-fetch-mode") != Some("navigate") { return Err(Resp::error(403, "cross-origin request blocked")) }      // a read caused by another page (an image tag, for one). Coming in by a link is allowed
    if ["GET", "HEAD"].contains(&q.method.as_str()) { return Ok(()) }
    let Some(src) = q.header("origin").or(q.header("referer")) else { return Ok(()) };      // messenger, curl
    let site = src.split_once("://").map_or("", |x| x.1).split(['/', '?', '#']).next().unwrap_or("");
    if ![Some(host), via].contains(&Some(site)) { return Err(Resp::error(403, "cross-origin request blocked")) }
    Ok(())
}

/// The control token. If the server has none, this stays shut, not open.
pub fn token(q: &Req, want: &str) -> Result<(), Resp> {
    if want.is_empty() { return Err(Resp::error(503, "the server has no control token (.env CONTROL_TOKEN)")) }
    let (want, got) = (format!("Bearer {want}").into_bytes(), q.header("authorization").unwrap_or("").as_bytes());
    let mut diff = want.len() ^ got.len();
    for (i, b) in got.iter().enumerate() { diff |= (b ^ want[i % want.len()]) as usize }      // look to the end, so that the time taken does not show where it went wrong
    if diff == 0 { Ok(()) } else { Err(Resp::error(401, "the control token is not right")) }
}
