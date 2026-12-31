//! Fetching from public addresses — the system's curl. Tests put saved answers in the place of Get.
use crate::Res;
use serde_json::Value;
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

/// (HTTP status, body). Not reachable = an error.
pub type Get<'a> = &'a dyn Fn(&str) -> Res<(u16, String)>;

/// Not reachable, 429 and 5xx are tried again after 5 s and 10 s (three times in all).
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

/// Only a JSON that came with 200 and is not a refusal.
pub fn json(get: Get, url: &str) -> Res<Value> {
    let (code, body) = get(url)?;
    if code != 200 { return Err(format!("{url}: HTTP {code} {}", body.chars().take(200).collect::<String>())) }
    let v = serde_json::from_str(&body).map_err(|e| format!("{url}: {e}"))?;
    if refused(&v) { return Err(format!("{url}: rejected {}", body.chars().take(200).collect::<String>())) }
    Ok(v)
}
/// Exchanges give refusals with HTTP 200 too: OKX = `code` is a number text other than "0", Bybit = retCode is not 0.
fn refused(v: &Value) -> bool {
    v["code"].as_str().is_some_and(|c| !c.is_empty() && c != "0" && c.bytes().all(|b| b.is_ascii_digit())) || v["retCode"].as_i64().is_some_and(|c| c != 0)
}
/// Exchanges also give numbers as text.
pub fn num(v: &Value) -> Option<f64> { v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|x| x.is_finite()) }

/// Many addresses → per address (HTTP status (not reachable or cut off = 0), body (the reason when 0), Retry-After in s).
pub type Many<'a> = &'a dyn Fn(&[String]) -> Vec<(u16, String, Option<f64>)>;
const MARK: &str = "\n@@at-jobs ";

/// One curl in order (reusing the connection), at most `rate` a second. The caller decides about asking again.
pub fn many(urls: &[String], rate: u32, secs: u32) -> Vec<(u16, String, Option<f64>)> {
    let run = || {
        let mut c = Command::new("curl").args(["-q", "-sS", "--compressed", "-m", &secs.to_string(), "--rate", &format!("{rate}/s"), "--max-filesize", "33554432", "-A", "generic-client", "-K", "-", "-w", &format!("{MARK}%{{http_code}} %{{exitcode}} %header{{retry-after}}\t%{{errormsg}}\n")])
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        c.stdin.take().unwrap().write_all(urls.iter().map(|u| format!("url = {}\n", crate::alerts::q(u))).collect::<String>().as_bytes())?;
        c.wait_with_output()
    };
    let text = match run() { Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(), Err(e) => { eprintln!("curl: {e}"); String::new() } };      // not one answer = all 0 below
    let mut rest = &text[..];
    urls.iter().map(|_| {
        let Some((body, t)) = rest.split_once(MARK) else { return (0, "curl left no answer".into(), None) };
        let (tail, next) = t.split_once('\n').unwrap_or((t, ""));
        rest = next;
        let (head, why) = tail.split_once('\t').unwrap_or((tail, ""));
        let mut x = head.splitn(3, ' ');
        let (code, exit, wait) = (x.next().unwrap_or(""), x.next().unwrap_or(""), x.next().unwrap_or(""));
        if exit != "0" { return (0, why.into(), None) }      // the status is 200 even when it was cut off — half a body is not used as an answer
        (code.parse().unwrap_or(0), body.into(), wait.parse().ok().filter(|x: &f64| x.is_finite() && *x >= 0.0))
    }).collect()
}
