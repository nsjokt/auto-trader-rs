//! 화면 점검(옛 render_check·board_live_check): 화면마다 넓은 폭·휴대폰 폭으로 열어 오류와 이상한 글을 찾고 그림을 남긴다. 관제판은 시간차로 — 그림 한 장은 '갱신이 멈춘 화면'과 '종목이 안 바뀌는 화면'을 못 잡는다(12-24 사용자 발견).
//! 읽기만 한다(주문·정지 버튼은 누르지 않는다). 목록·칸 바꾸기는 버리는 새 프로필 안이라 사용자의 화면은 그대로다.
//! 크롬과는 `--remote-debugging-pipe`(파일 3 으로 주고 4 로 받는다, 말마다 NUL)로 말한다 — WebSocket 이 필요 없다.
use crate::Res;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const SIZES: [(&str, u32, u32); 2] = [("wide", 1600, 1000), ("phone", 390, 844)];
pub const PAGES: [&str; 7] = ["/app/", "/app/engines", "/app/chart", "/app/ops", "/app/pine", "/app/assist", "/app/settlement"];
/// 칸 글자(' · ' 로 나눈 조각)가 이 값과 똑같으면 코드 값이 그대로 나간 것(12-24 failed·stop_loss·UNKNOWN…). 긴 글(판단 이유·로그)은 안 본다.
const RAW: &str = "ok failed partial active paused off none stale bad long short swing signal stop tp trail stop_loss tp_trail time_stop sma_exit rebalance trend revert flat null undefined NaN OK STALE UNKNOWN NOT_MONITORABLE FLOOD";

/// 크롬: 환경 변수 CHROME → playwright 가 받아 둔 가장 새 headless shell → 맥에 깔린 크롬.
pub fn chrome() -> Res<PathBuf> {
    if let Some(p) = std::env::var_os("CHROME") { return Ok(p.into()) }
    let home = PathBuf::from(std::env::var_os("HOME").ok_or("no HOME")?);
    let ver = |p: &Path| p.file_name().and_then(|n| n.to_str()?.strip_prefix("chromium_headless_shell-")?.parse::<u32>().ok());
    let d = home.join("Library/Caches/ms-playwright");
    let mut l: Vec<PathBuf> = if d.exists() { crate::ls(&d)?.into_iter().filter(|p| ver(p).is_some()).collect() } else { vec![] };
    l.sort_by_key(|p| std::cmp::Reverse(ver(p)));
    l.into_iter().map(|p| p.join("chrome-headless-shell-mac-arm64/chrome-headless-shell")).chain([PathBuf::from("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")]).find(|p| p.exists())
        .ok_or_else(|| "no Chrome — give the program in the environment variable CHROME".into())
}

pub struct Tab { child: Child, tx: ChildStdin, rx: Receiver<Value>, id: u64, session: String, dir: PathBuf, pub errs: Vec<String> }
impl Drop for Tab {
    fn drop(&mut self) {
        self.child.kill().ok();      // 이미 끝났을 수 있다
        self.child.wait().ok();      // 위에서 끝냈다 — 좀비만 거둔다
        std::fs::remove_dir_all(&self.dir).ok();      // 임시 프로필
    }
}
impl Tab {
    pub fn open(w: u32, h: u32) -> Res<Tab> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("at_ops_chrome_{}_{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        let mut child = Command::new("sh").args(["-c", r#"exec "$@" 3<&0 4>&1 </dev/null >/dev/null 2>&1"#, "sh"]).arg(chrome()?)
            .args(["--headless", "--remote-debugging-pipe", "--no-first-run", "--hide-scrollbars", "--mute-audio"]).arg(format!("--user-data-dir={}", dir.display())).arg("about:blank")
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| format!("Chrome: {e}"))?;
        let (tx, out) = (child.stdin.take().ok_or("no input to Chrome")?, child.stdout.take().ok_or("no output from Chrome")?);
        let (send, rx) = channel();
        std::thread::spawn(move || for m in std::io::BufReader::new(out).split(0) {
            let Ok(m) = m else { break };      // 끊김 = 받는 쪽이 '크롬이 끝남'으로 안다
            if send.send(serde_json::from_slice(&m).unwrap_or_else(|e| json!({"broken": e.to_string()}))).is_err() { break }
        });
        let mut t = Tab { child, tx, rx, id: 0, session: String::new(), dir, errs: vec![] };
        let id = t.call("Target.createTarget", json!({"url": "about:blank"}))?["targetId"].clone();
        t.session = t.call("Target.attachToTarget", json!({"targetId": id, "flatten": true}))?["sessionId"].as_str().ok_or("Chrome: could not open a tab")?.into();
        for m in ["Page.enable", "Runtime.enable", "Network.enable"] { t.call(m, json!({}))?; }
        t.call("Emulation.setDeviceMetricsOverride", json!({"width": w, "height": h, "deviceScaleFactor": 1, "mobile": false}))?;
        Ok(t)
    }
    fn hear(&mut self, m: &Value) {
        let p = &m["params"];
        let short = |s: String| s.chars().take(200).collect::<String>();
        let e = match m["method"].as_str() {
            Some("Runtime.consoleAPICalled") if p["type"] == "error" => format!("console: {}", p["args"].as_array().into_iter().flatten().map(|a| a["value"].as_str().or(a["description"].as_str()).map_or_else(|| a.to_string(), String::from)).collect::<Vec<_>>().join(" ")),
            Some("Runtime.exceptionThrown") => format!("error on the screen: {}", p["exceptionDetails"]["exception"]["description"].as_str().or(p["exceptionDetails"]["text"].as_str()).unwrap_or("unknown")),
            Some("Network.responseReceived") if p["response"]["status"].as_i64().is_some_and(|s| s >= 400) => format!("HTTP {} {}", p["response"]["status"], p["response"]["url"].as_str().unwrap_or("")),
            Some("Network.loadingFailed") if p["canceled"] != true => format!("request failed {}", p["errorText"]),
            _ => if let Some(b) = m["broken"].as_str() { format!("what Chrome said is broken: {b}") } else { return },
        };
        self.errs.push(short(e));
    }
    pub fn call(&mut self, method: &str, params: Value) -> Res<Value> {
        self.id += 1;
        let mut m = json!({"id": self.id, "method": method, "params": params});
        if !self.session.is_empty() { m["sessionId"] = self.session.as_str().into() }
        self.tx.write_all(format!("{m}\0").as_bytes()).and_then(|_| self.tx.flush()).map_err(|e| format!("speaking to Chrome: {e}"))?;
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let m = match self.rx.recv_timeout(end.saturating_duration_since(Instant::now())) { Ok(m) => m, Err(RecvTimeoutError::Timeout) => return Err(format!("Chrome {method}: no answer for 30 s")), Err(RecvTimeoutError::Disconnected) => return Err(format!("Chrome ended ({method})")) };
            if m["id"] != self.id { self.hear(&m); continue }
            if !m["error"].is_null() { return Err(format!("Chrome {method}: {}", m["error"])) }
            return Ok(m["result"].clone())
        }
    }
    pub fn eval(&mut self, js: &str) -> Res<Value> {
        let r = self.call("Runtime.evaluate", json!({"expression": js, "returnByValue": true, "awaitPromise": true}))?;
        if !r["exceptionDetails"].is_null() { return Err(format!("the script run on the screen failed: {}", r["exceptionDetails"]["exception"]["description"].as_str().unwrap_or("unknown"))) }
        Ok(r["result"]["value"].clone())
    }
    pub fn go(&mut self, url: &str) -> Res<()> {
        let r = self.call("Page.navigate", json!({"url": url}))?;
        match r["errorText"].as_str() { Some(e) => Err(format!("{url}: could not be opened ({e})")), None => Ok(()) }
    }
    /// js 가 참이 될 때까지. 반환 = 됐나(옮겨 가는 중의 오류는 아직으로 본다).
    pub fn until(&mut self, js: &str, s: f64) -> bool {
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < s && !crate::stopped() {
            if self.eval(&format!("!!({js})")).is_ok_and(|v| v == true) { return true }
            crate::nap(0.2);
        }
        false
    }
    pub fn shot(&mut self, to: &Path) -> Res<()> {
        let s = self.call("Page.getLayoutMetrics", json!({}))?["cssContentSize"].clone();
        let r = self.call("Page.captureScreenshot", json!({"captureBeyondViewport": true, "clip": {"x": 0, "y": 0, "width": s["width"], "height": s["height"], "scale": 1}}))?;
        let png = unbase64(r["data"].as_str().unwrap_or("")).filter(|b| b.starts_with(b"\x89PNG")).ok_or("the picture is no PNG")?;
        std::fs::write(to, png).map_err(|e| format!("{}: {e}", to.display()))
    }
}
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let v = |c: u8| Some(match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' => 62, b'/' => 63, _ => return None } as u32);
    let s = s.trim_end_matches('=').as_bytes();
    if s.is_empty() || s.len() % 4 == 1 { return None }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for c in s.chunks(4) {
        let n = c.iter().try_fold(0u32, |a, x| Some(a << 6 | v(*x)?))? << (6 * (4 - c.len()));
        out.extend_from_slice(&n.to_be_bytes()[1..c.len()]);
    }
    Some(out)
}

/// 주소가 고른 전략·종목과 차트 화면이 실제로 연 것(sel = 'mode|strat|coin|…')이 다르면 그 설명. 목록에 없는 전략은 화면이 말없이 다른 전략으로 연다(12-25).
pub fn other(path: &str, sel: Option<&str>) -> Option<String> {
    let got: Vec<&str> = sel?.split('|').collect();
    if got.len() < 3 { return None }
    let ask = |k: &str| path.split_once('?')?.1.split('&').find_map(|x| x.strip_prefix(k)?.strip_prefix('='));
    let diff: Vec<String> = [("strat", 1), ("coin", 2)].into_iter().filter_map(|(k, i)| ask(k).filter(|v| *v != got[i]).map(|v| format!("{k}={v} → screen {}", got[i]))).collect();
    (!diff.is_empty()).then(|| format!("something else than the address opened: {}", diff.join(", ")))
}

/// 화면들을 두 폭으로 열어 본다. 반환 = 문제들.
pub fn pages(base: &str, paths: &[String], out: &Path, wait: f64) -> Res<Vec<String>> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut bad = vec![];
    for (size, w, h) in SIZES {
        for path in paths {
            if crate::stopped() { return Err("stop signal".into()) }
            let mut t = Tab::open(w, h)?;
            t.go(&format!("{base}{path}"))?;
            if !t.until("document.readyState === 'complete'", 20.0) { bad.push(format!("[{size} {path}] did not open within 20 s")) }
            crate::nap(wait);
            let name = path.trim_matches('/').replace(|c: char| !c.is_ascii_alphanumeric(), "_");
            t.shot(&out.join(format!("{size}_{name}.png")))?;
            let v = t.eval(&format!(r#"(() => {{ const raw = new Set({}.split(' ')), text = document.body.innerText; return {{
                empty: text.trim().length < 20, shown: text.match(/[^\n]*(?:Failed: |failed: |Unknown strategy|[Uu]nreadable|Could not load|could not be loaded|Could not read|Loading)[^\n]*/g) ?? [], wide: document.documentElement.scrollWidth - innerWidth,
                raw: [...new Set([...document.querySelectorAll('td, .detail, .stats b, .note')].flatMap(e => e.textContent.split(' · ')).map(s => s.trim()).filter(s => raw.has(s)))],
                sel: window.__appChart ? window.__appChart.sel() : null }} }})()"#, json!(RAW)))?;
            let mut l = std::mem::take(&mut t.errs);
            if v["empty"] == true { l.push("empty screen".into()) }
            if let Some(n) = v["wide"].as_i64().filter(|n| *n > 1) { l.push(format!("{n} pixels too wide")) }
            for x in v["shown"].as_array().into_iter().flatten() { l.push(format!("error text on the screen: {}", x.as_str().unwrap_or("").chars().take(120).collect::<String>())) }
            for x in v["raw"].as_array().into_iter().flatten() { l.push(format!("a code value is shown as it is: {}", x.as_str().unwrap_or(""))) }
            l.extend(other(path, v["sel"].as_str()));
            println!("{} {size} {path}", if l.is_empty() { "✓" } else { "✗" });
            bad.extend(l.into_iter().map(|x| format!("[{size} {path}] {x}")));
        }
    }
    Ok(bad)
}

/// 관제판을 시간차로. 반환 = (틀린 것, 못 본 것 — 시장이 조용하면 값이 바뀌는지를 알 수 없다: 통과라고 하지 않는다).
pub fn board(base: &str, secs: usize) -> Res<(Vec<String>, Vec<String>)> {
    const READY: &str = "document.querySelector('[data-panel=candles] canvas') && document.querySelector('[data-panel=book] .r.n b') && document.querySelector('[data-panel=tape] tbody tr') && !document.querySelector('[data-panel=candles].wait')";
    let (mut bad, mut unsure) = (vec![], vec![]);
    let mut ok = |c: bool, s: String| { println!("{} {s}", if c { "✓" } else { "✗" }); if !c { bad.push(s) } };
    let mut t = Tab::open(1600, 1000)?;
    let look = |t: &mut Tab| t.eval(include_str!("../screen/look.js"));
    t.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": include_str!("../screen/spy.js")}))?;
    // the panels sit under "Details", folded for a new browser — open the four sections the way a user who opened them would have them stored
    t.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": r#"localStorage.setItem('at.board.open', '{"market":true,"risk":true,"records":true,"research":true}')"#}))?;
    t.go(&format!("{base}/app/"))?;
    if !t.until(READY, 25.0) { return Err("chart, order book and fills of the board did not come up within 25 s".into()) }
    crate::nap(1.5);
    // ① 시간차: 값이 응답을 따라 바뀌는가
    let first = look(&mut t)?;
    let mut rows = vec![];
    for _ in 0..secs { crate::nap(1.0); rows.push(look(&mut t)?) }
    let last = rows.last().ok_or("--secs is at least 1")?.clone();
    let list = |v: &Value| v["book"].as_array().cloned().unwrap_or_default();
    let (b0, b1) = (list(&first), list(&last));
    let kinds = |l: Vec<&Value>| l.into_iter().map(Value::to_string).collect::<std::collections::BTreeSet<_>>().len();
    let new = b1.get(b0.len()..).unwrap_or_default();
    let (n_book, n_tape, moved) = (new.len(), last["nTape"].as_u64().unwrap_or(0).saturating_sub(first["nTape"].as_u64().unwrap_or(0)), kinds(new.iter().collect()));
    let prices = new.iter().map(|b| format!("{} {}", b[1], b[2])).collect::<std::collections::BTreeSet<_>>().len();      // 틱이 굵은 종목은 조용한 밤에 1분 동안 한 값에 머문다(12-27 SOL) — 그때도 수량은 바뀐다
    let of = |k: &str| kinds(rows.iter().map(|r| &r[k]).collect());
    ok(first["vis"] == "visible", format!("the screen is visible ({}) — a hidden tab stops refreshing", first["vis"]));
    ok(n_book as f64 >= secs as f64 * 0.6, format!("order book answers {n_book} in {secs} s (every 1 s)"));
    ok(n_tape as f64 >= secs as f64 * 0.25, format!("fills answers {n_tape} in {secs} s (every 2 s)"));
    if moved < 3 { println!("? only {moved} different order books from the server in {secs} s"); unsure.push(format!("values that change: only {moved} different order books from the server in {secs} s (quiet market) — again with a larger --secs")) } else {
        ok(of("rows") >= 2, format!("the order book panel changes: screen {} / server {moved} different ones", of("rows")));
    }
    if prices < 3 { println!("- only {prices} different prices, so whether the chart follows the price is not looked at") } else {
        ok(of("px") >= 2, format!("the current price above the chart changes: screen {} / server {prices} different ones", of("px")));
        ok(of("canvas") >= 2, format!("the chart is drawn again: {} different ones", of("canvas")));
    }
    // ② 종목·주기 → 차트·호가·체결이 같이
    let to = if last["coin"] == "XRP" { "ETH" } else { "XRP" };
    let click = |t: &mut Tab, all: &str, has: &str| -> Res<()> { match t.eval(&format!("(() => {{ const e = [...document.querySelectorAll({})].find(e => e.textContent.includes({})); e?.click(); return !!e }})()", json!(all), json!(has)))? { Value::Bool(true) => Ok(()), _ => Err(format!("nothing to press: {all} '{has}'")) } };
    click(&mut t, ".board .watch", to)?;
    t.until(&format!("['candles', 'book', 'tape'].every(k => (window.__seen[k] ?? []).at(-1)?.[0] === '{to}' && !document.querySelector(`[data-panel=${{k}}].wait`))"), 12.0);      // 안 됐으면 아래 판정이 무엇이 안 바뀌었는지 적는다
    crate::nap(1.2);
    let a = look(&mut t)?;
    let has = |v: &Value, k: &str| v[k].as_str().is_some_and(|s| s.contains(to));
    ok(a["coin"] == to && has(&a, "bookTitle") && has(&a, "bookNote") && has(&a, "tapeTitle"), format!("pressing {to} in the watchlist brings chart, order book and fills to {to}: {} · {} · {} · {}", a["coin"], a["bookTitle"], a["bookNote"], a["tapeTitle"]));
    ok(a["canvas"] != last["canvas"] && a["wait"] == false, "the chart changes to the new symbol".into());
    let (want, code) = if a["tf"] == "15m" { ("1h", "1h") } else { ("15m", "15m") };
    let before = a["canvas"].clone();
    click(&mut t, "[data-panel=candles] .seg button", want)?;
    t.until(&format!("((c) => c && c[0] === '{to}' && c[1] === '{code}')((window.__seen.candles ?? []).at(-1)) && !document.querySelector('[data-panel=candles].wait')"), 12.0);
    crate::nap(1.2);
    let a = look(&mut t)?;
    ok(a["tf"] == want && a["candles"][1] == code && a["canvas"] != before, format!("interval changed to {want} (bars received {})", a["candles"]));
    // ③ 목록 편집이 새로 고침 뒤에도 남는가
    const HEAT: &str = "[...document.querySelectorAll('.board section')].find(s => s.querySelector('.heat'))";
    let n0 = a["tiles"].as_i64().unwrap_or(0);
    let tiles = |t: &mut Tab, n: i64| t.until(&format!("document.querySelectorAll('.board .heat > div').length === {n}"), 12.0);
    t.eval(&format!("{HEAT}.querySelector('h2 button').click()"))?;
    crate::nap(0.3);
    t.eval(&format!("{HEAT}.querySelector('.heat .x').click()"))?;
    ok(tiles(&mut t, n0 - 1), format!("taking a symbol out of today's moves: {n0} → {} tiles", n0 - 1));
    t.call("Page.reload", json!({}))?;
    crate::nap(1.0);
    ok(t.until(READY, 25.0), "comes up again after a reload".into());
    crate::nap(2.5);
    let a = look(&mut t)?;
    ok(a["tiles"] == n0 - 1 && a["coin"] == to && a["tf"] == want, format!("the same after a reload: moves {} tiles · chart {} {}", a["tiles"], a["coin"], a["tf"]));
    t.eval(&format!("{HEAT}.querySelector('h2 button').click()"))?;
    crate::nap(0.3);
    click(&mut t, ".board section button", "Back to the default list")?;
    ok(tiles(&mut t, n0), format!("back to the default list: {n0} tiles again"));
    // ④ 칸 숨기기
    let c0 = look(&mut t)?["cards"].as_i64().unwrap_or(0);
    click(&mut t, "button", "Choose panels")?;
    crate::nap(0.3);
    click(&mut t, ".board .cards label", "Live fills")?;
    crate::nap(0.4);
    let hid = look(&mut t)?;
    ok(hid["cards"] == c0 - 1 && hid["tapeTitle"].is_null(), format!("hiding the live fills panel: {c0} → {} panels", hid["cards"]));
    click(&mut t, "button", "Show all")?;
    crate::nap(0.4);
    let end = look(&mut t)?;
    ok(end["cards"] == c0, format!("show all → {} panels", end["cards"]));
    t.errs.extend(end["spyErrors"].as_array().into_iter().flatten().map(|e| format!("reading the answer: {e}")));
    ok(t.errs.is_empty(), format!("no console or screen error, no 4xx/5xx {}", t.errs.iter().take(4).cloned().collect::<Vec<_>>().join(" | ")));
    Ok((bad, unsure))
}
