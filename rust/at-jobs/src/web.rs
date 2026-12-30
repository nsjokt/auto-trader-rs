//! 공개 주소에서 받기 — 시스템 curl. 시험은 Get 자리에 저장한 답을 넣는다.
use crate::Res;
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

/// (HTTP 상태, 본문). 못 닿으면 오류.
pub type Get<'a> = &'a dyn Fn(&str) -> Res<(u16, String)>;

/// 못 닿음·429·5xx 는 5초·10초 뒤 다시(모두 세 번).
pub fn get(url: &str) -> Res<(u16, String)> {
    let mut r = once(url);
    for wait in [5, 10] {
        if r.as_ref().is_ok_and(|x| x.0 != 429 && x.0 < 500) { break }
        std::thread::sleep(Duration::from_secs(wait));
        r = once(url);
    }
    r
}
fn once(url: &str) -> Res<(u16, String)> {
    let o = Command::new("curl").args(["-q", "-sS", "--compressed", "-m", "30", "--max-filesize", "33554432", "-A", "generic-client", "-w", "\n%{http_code}", url]).output().map_err(|e| format!("curl: {e}"))?;
    if !o.status.success() { return Err(format!("{url}: {}", String::from_utf8_lossy(&o.stderr).trim())) }
    let t = String::from_utf8(o.stdout).map_err(|e| format!("{url}: {e}"))?;
    let (body, code) = t.rsplit_once('\n').ok_or("shape of curl's answer")?;
    Ok((code.parse().map_err(|_| format!("{url}: status {code}"))?, body.into()))
}

/// 200 이고 거절이 아닌 JSON 만.
pub fn json(get: Get, url: &str) -> Res<Value> {
    let (code, body) = get(url)?;
    if code != 200 { return Err(format!("{url}: HTTP {code} {}", body.chars().take(200).collect::<String>())) }
    let v = serde_json::from_str(&body).map_err(|e| format!("{url}: {e}"))?;
    if refused(&v) { return Err(format!("{url}: rejected {}", body.chars().take(200).collect::<String>())) }
    Ok(v)
}
/// 거래소는 거절도 HTTP 200 으로 준다: OKX = code 가 "0" 이 아닌 숫자 글자, Bybit = retCode 가 0 이 아님.
fn refused(v: &Value) -> bool {
    v["code"].as_str().is_some_and(|c| !c.is_empty() && c != "0" && c.bytes().all(|b| b.is_ascii_digit())) || v["retCode"].as_i64().is_some_and(|c| c != 0)
}
/// 거래소는 숫자를 글자로도 준다.
pub fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite()) }

/// 주소 여럿 → 주소마다 (HTTP 상태(못 닿음·도중에 끊김 = 0), 본문(0 이면 까닭), Retry-After 초).
pub type Many<'a> = &'a dyn Fn(&[String]) -> Vec<(u16, String, Option<f64>)>;
const MARK: &str = "\n@@at-jobs ";

/// curl 하나로 차례대로(연결을 다시 쓴다), 초당 rate 개까지. 다시 묻기는 부른 쪽이 정한다.
pub fn many(urls: &[String], rate: u32, secs: u32) -> Vec<(u16, String, Option<f64>)> {
    let run = || {
        let mut c = Command::new("curl").args(["-q", "-sS", "--compressed", "-m", &secs.to_string(), "--rate", &format!("{rate}/s"), "--max-filesize", "33554432", "-A", "generic-client", "-K", "-", "-w", &format!("{MARK}%{{http_code}} %{{exitcode}} %header{{retry-after}}\t%{{errormsg}}\n")])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        c.stdin.take().unwrap().write_all(urls.iter().map(|u| format!("url = {}\n", crate::alerts::q(u))).collect::<String>().as_bytes())?;
        c.wait_with_output()
    };
    let text = match run() { Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(), Err(e) => { eprintln!("curl: {e}"); String::new() } };      // 답이 하나도 없음 = 아래에서 모두 0
    let mut rest = &text[..];
    urls.iter().map(|_| {
        let Some((body, t)) = rest.split_once(MARK) else { return (0, "curl left no answer".into(), None) };
        let (tail, next) = t.split_once('\n').unwrap_or((t, ""));
        rest = next;
        let (head, why) = tail.split_once('\t').unwrap_or((tail, ""));
        let mut x = head.splitn(3, ' ');
        let (code, exit, wait) = (x.next().unwrap_or(""), x.next().unwrap_or(""), x.next().unwrap_or(""));
        if exit != "0" { return (0, why.into(), None) }      // 받다가 끊겨도 상태는 200 이다 — 반쪽 본문을 답으로 쓰지 않는다
        (code.parse().unwrap_or(0), body.into(), wait.parse().ok().filter(|x: &f64| x.is_finite() && *x >= 0.0))
    }).collect()
}
