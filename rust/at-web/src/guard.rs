//! 관문 — 주소 함수가 불리기 전에 모든 요청이 지난다.
use at_data::httpd::{Req, Resp};

/// 우리 이름으로 온 요청인가: 맥 안(127.0.0.1·localhost), 컨테이너·테일스케일의 짧은 이름, *.ts.net.
/// 점이 든 남의 이름은 DNS 를 우리 쪽으로 돌린 페이지일 수 있다 — 그러면 Origin 과 Host 가 같아 출처 확인을 지나간다.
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
    let via = q.header("x-forwarded-host");      // 테일스케일 대리 서버는 Host 를 127.0.0.1 로 바꾸고 원래 이름을 여기 적는다
    if ![Some(host), via].into_iter().flatten().all(our_name) { return Err(Resp::error(421, "unknown host")) }
    if q.header("sec-fetch-site") == Some("cross-site") && q.header("sec-fetch-mode") != Some("navigate") { return Err(Resp::error(403, "cross-origin request blocked")) }      // 남의 페이지가 시킨 읽기(그림 태그 따위). 링크로 들어오는 것은 연다
    if ["GET", "HEAD"].contains(&q.method.as_str()) { return Ok(()) }
    let Some(src) = q.header("origin").or(q.header("referer")) else { return Ok(()) };      // 메신저·curl
    let site = src.split_once("://").map_or("", |x| x.1).split(['/', '?', '#']).next().unwrap_or("");
    if ![Some(host), via].contains(&Some(site)) { return Err(Resp::error(403, "cross-origin request blocked")) }
    Ok(())
}

/// 제어 토큰. 서버에 없으면 열리지 않고 닫힌다.
pub fn token(q: &Req, want: &str) -> Result<(), Resp> {
    if want.is_empty() { return Err(Resp::error(503, "the server has no control token (.env CONTROL_TOKEN)")) }
    let (want, got) = (format!("Bearer {want}").into_bytes(), q.header("authorization").unwrap_or("").as_bytes());
    let mut diff = want.len() ^ got.len();
    for (i, b) in got.iter().enumerate() { diff |= (b ^ want[i % want.len()]) as usize }      // 어디서 틀렸는지가 걸린 시간에 드러나지 않게 끝까지 본다
    if diff == 0 { Ok(()) } else { Err(Resp::error(401, "the control token is not right")) }
}
