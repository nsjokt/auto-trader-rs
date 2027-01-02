//! Operates the chart page in a real browser: what only mouse, canvas and timing can show. The screen tests (`webapp/src/review`) run the same page without a browser and hold the marks, overlays and failure texts in detail.
//! Reads the real bars; drawings and alerts never reach the server (`screen/chart.js`), and a run in which the page tried any other write fails.
use crate::{nap, screen::Tab, Res};
use serde_json::{json, Value};

struct Page { t: Tab, bad: Vec<String> }
impl Page {
    fn ok(&mut self, c: bool, s: impl Into<String>) { let s = s.into(); println!("{} chart: {s}", if c { "✓" } else { "✗" }); if !c { self.bad.push(format!("chart: {s}")) } }
    fn js(&mut self, s: &str) -> Res<Value> { self.t.eval(s) }
    fn num(&mut self, s: &str) -> Res<i64> { self.js(s)?.as_f64().map(|x| x as i64).ok_or_else(|| format!("not a number on the chart page: {s}")) }
    fn text(&mut self, sel: &str) -> Res<String> { Ok(self.js(&format!("document.querySelector({})?.innerText ?? ''", json!(sel)))?.as_str().unwrap_or("").into()) }
    fn press(&mut self, sel: &str) -> Res<()> {
        let r = self.js(&format!("(e => {{ if (!e || e.disabled) return false; e.click(); return true }})(document.querySelector({}))", json!(sel)))?;
        nap(0.3);
        if r == true { Ok(()) } else { Err(format!("nothing to press on the chart page: {sel}")) }
    }
    /// The list with this label. React listens to the change event, and only when the value was set past it.
    fn pick(&mut self, label: &str, value: &str) -> Res<()> {
        let r = self.js(&format!("((e, v) => {{ if (!e || ![...e.options].some(o => o.value === v)) return false; Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set.call(e, v); e.dispatchEvent(new Event('change', {{ bubbles: true }})); return true }})(document.querySelector('select[aria-label={}]'), {})", json!(label), json!(value)))?;
        if r == true { Ok(()) } else { Err(format!("the list '{label}' of the chart page has no '{value}'")) }
    }
    /// A mouse: moves there, waits, presses. Two presses at one spot without a move in between are swallowed by the chart library.
    fn mouse(&mut self, (x, y): (f64, f64)) -> Res<()> {
        for (kind, button, n) in [("mouseMoved", "none", 0), ("mousePressed", "left", 1), ("mouseReleased", "left", 1)] {
            self.t.call("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "clickCount": n}))?;
            if n == 0 { nap(0.3) }
        }
        nap(0.5);
        Ok(())
    }
    fn esc(&mut self) -> Res<()> {
        for kind in ["keyDown", "keyUp"] { self.t.call("Input.dispatchKeyEvent", json!({"type": kind, "key": "Escape", "code": "Escape", "windowsVirtualKeyCode": 27}))?; }
        nap(0.3);
        Ok(())
    }
    /// A spot of the price pane, as shares of its width and height.
    fn spot(&mut self, x: f64, y: f64) -> Res<(f64, f64)> {
        let b = self.js("(r => [r.left, r.top, r.width, r.height])(document.querySelector('#pPrice').getBoundingClientRect())")?;
        let at = |i: usize| b[i].as_f64().ok_or("the chart has no place on the page");
        Ok((at(0)? + at(2)? * x, at(1)? + at(3)? * y))
    }
    fn bars(&mut self) -> Res<i64> { self.num("window.__appChart.bars().length") }
    fn drawn(&mut self) -> Res<i64> { self.num("document.querySelectorAll('.cobjtree .otx').length") }
    fn drawn_soon(&mut self, n: i64) -> Res<bool> { self.t.until(&format!("document.querySelectorAll('.cobjtree .otx').length === {n}"), 12.0); Ok(self.drawn()? == n) }
    fn up(&mut self) -> Res<()> { if self.t.until("window.__appChart && window.__appChart.bars().length > 20", 30.0) { nap(1.5); Ok(()) } else { Err(format!("the chart page drew no bars within 30 s: {}", self.text(".cstatus")?)) } }
    fn reload(&mut self) -> Res<()> { self.t.call("Page.reload", json!({}))?; nap(1.0); self.up() }
    fn fail(&mut self, what: &[&str]) -> Res<()> {
        let l: serde_json::Map<String, Value> = what.iter().map(|w| (w.to_string(), "made to fail by the check".into())).collect();
        self.js(&format!("window.__check.set(m => {{ m.fail = {} }})", Value::Object(l))).map(|_| ())
    }
    fn shows(&mut self, sel: &str, what: &str, s: f64) -> bool { self.t.until(&format!("(document.querySelector({})?.innerText ?? '').includes({})", json!(sel), json!(what)), s) }
}

/// Returns = what is wrong. What the day gives no chance to try (nothing held, two coins at one price) is printed with a dash and is no failure: unlike a quiet board, a later run is no better.
pub fn chart(base: &str) -> Res<Vec<String>> {
    let mut p = Page { t: Tab::open(1600, 1000)?, bad: vec![] };
    let skip = |s: &str| println!("- chart: {s}");
    p.t.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": include_str!("../screen/chart.js")}))?;
    p.t.go(&format!("{base}/app/chart"))?;      // what it opens by itself may be a page with two markets, without these bars
    if !p.t.until("window.__check && document.querySelector('.ctool')", 30.0) { return Err("the chart page did not open within 30 s".into()) }
    // a running strategy with one chart and dollar prices, and a strategy with two markets side by side
    let all = p.js("fetch('/api/live/strategies').then(r => r.json())")?;
    let of = |f: &dyn Fn(&Value) -> bool| all.as_object().and_then(|m| m.iter().find(|(_, v)| v["operating"] == true && v["watchlist"].as_array().is_some_and(|w| w.len() > 1) && f(v)).map(|(k, v)| (k.clone(), v.clone())));
    let (strat, meta) = of(&|v| v["view"] != "split" && ["binance", "okx"].iter().any(|x| v["exchange"] == *x)).ok_or("no running strategy with two coins on one chart — nothing to operate the chart with")?;
    let coin = |v: &Value, i: usize| v["watchlist"][i].as_str().map(String::from).ok_or("the symbol list holds something that is no text");
    let (a, b) = (coin(&meta, 0)?, coin(&meta, 1)?);
    p.t.go(&format!("{base}/app/chart?strat={strat}&coin={a}"))?;
    nap(1.0);
    p.up()?;
    nap(2.5);      // what the page loads by itself on opening
    let n = p.bars()?;
    let s = p.text(".cstatus")?;
    p.ok(n > 50 && s.contains("bars"), format!("{strat} {a} comes up: {n} bars · '{s}'"));

    // past bars of the symbol before, arriving after the change of symbol
    let last = |p: &mut Page| p.js("window.__appChart.bars().at(-1).c");
    let pa = last(&mut p)?.as_f64().unwrap_or(0.0);
    p.js("window.__check.hist.length = 0; window.__check.slow = 2500; window.__appChart.lazy(0)")?;
    nap(0.4);
    let asked = p.num("window.__check.hist.length")?;
    p.pick("Symbol", &b)?;
    let moved = p.t.until(&format!("window.__appChart.sel().split('|')[2] === {}", json!(b)), 10.0);
    nap(6.5);
    p.js("window.__check.slow = 0")?;
    let pb = last(&mut p)?.as_f64().unwrap_or(0.0);
    let jump = p.js("window.__appChart.bars().map(b => b.c).reduce(([m, x], c) => [Math.max(m, x ? Math.max(c / x, x / c) : 1), c], [1, 0])[0]")?.as_f64().unwrap_or(f64::MAX);
    if asked == 0 { skip("no past bars were asked for, so a late answer could not be tried") }
    else if (pa / pb).max(pb / pa) < 4.0 { skip(&format!("{a} and {b} cost about the same, so mixed bars could not be told apart")) }
    else { p.ok(moved && jump < 3.0, format!("bars of {a} that come late stay out of the chart of {b} (largest step between two bars {jump:.2}×)")) }

    // the past bars of another interval are asked for in that interval
    p.js("window.__check.hist.length = 0")?;
    p.js("[...document.querySelectorAll('.ctool .seg button')].find(b => b.textContent === '4h')?.click()")?;
    let on = p.t.until("window.__appChart.sel().endsWith('|4h')", 10.0);
    nap(2.5);
    p.js("window.__appChart.lazy(0)")?;
    nap(2.5);
    let asked = p.js("window.__check.hist")?;
    let asked: Vec<&str> = asked.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    p.ok(on && !asked.is_empty() && asked.iter().all(|u| u.contains("interval=4h")), format!("past bars of the 4h chart are asked for as 4h ({} requests)", asked.len()));

    // an indicator stays after a reload; Escape closes the list
    p.press("#addInd")?;
    p.js("(c => { if (c && !c.checked) c.click() })([...document.querySelectorAll('#indMenu label')].find(l => l.textContent.trim() === 'RSI')?.querySelector('input'))")?;
    nap(0.3);
    p.esc()?;
    let shut = p.js("!document.querySelector('#indMenu')")?;
    p.reload()?;
    let kept = p.js("!!document.querySelector('.chip[data-k=rsi]')")?;
    p.ok(shut == true && kept == true, format!("Escape closes the list of indicators ({shut}), RSI is still there after a reload ({kept})"));
    p.pick("Preset", "clean")?;
    nap(1.5);

    // drawing with the mouse
    let at = p.spot(0.5, 0.45)?;
    p.press("#draw-t")?;
    p.mouse(at)?;
    p.mouse(at)?;
    let (one, still) = (p.drawn()?, p.js("document.querySelector('#draw-t').className")? == "on");
    p.esc()?;
    let off = p.js("document.querySelector('#draw-t').className")? != "on";
    p.ok(one == 1 && still && off, format!("a trend line takes two presses ({one} drawn), the tool stays chosen ({still}) until Escape ({off})"));
    p.mouse(at)?;
    let red = "[data-dec=\"#ef5350\"]";
    let open = p.js("document.querySelector('.drawedit').style.display === 'block'")? == true;
    p.ok(open, "pressing the line opens its editor");
    if open {
        p.press(&format!(".drawedit {red}"))?;
        nap(1.5);      // saved 0.8 s after the last change
        p.reload()?;
        let back = p.drawn_soon(1)?;
        p.mouse(at)?;
        let colour = p.js(&format!("document.querySelector('.drawedit {red}')?.style.outline.includes('solid') ?? false"))?;
        p.ok(back && colour == true, format!("the line and its colour are there after a reload ({back}, {colour})"));
        if p.js("!!document.querySelector('.drawedit [data-ded]')")? == true { p.press(".drawedit [data-ded]")? }
        let gone = p.drawn()?;
        p.ok(gone == 0, format!("'Delete' takes the line away ({gone} left)"));
    }
    p.esc()?;
    p.press("#draw-more")?;
    for (i, (k, presses)) in [("hr", 1), ("v", 1), ("pos", 3), ("ray", 2)].into_iter().enumerate() {
        let before = p.drawn()?;
        p.press(&format!("#draw-{k}"))?;
        for j in 0..presses { p.mouse((at.0 - 200.0 + 90.0 * i as f64 + 25.0 * j as f64, at.1 - 60.0 + 40.0 * j as f64))? }
        p.esc()?;
        let now = p.drawn()?;
        p.ok(now == before + 1, format!("tool '{k}': {presses} presses make one drawing ({before} → {now})"));
    }
    let n = p.drawn()?;
    nap(1.5);
    p.reload()?;
    let back = p.drawn_soon(n)?;
    p.ok(back, format!("all {n} drawings are there after a reload"));
    // what was saved in the shape used before 2026-12-17
    p.js(r#"(() => { const t = window.__appChart.bars().slice(-30, -27).map(b => Math.floor(Date.parse(b.t.endsWith('Z') ? b.t : b.t + 'Z') / 1000)), c = window.__appChart.bars().at(-1).c;
        const old = { h: [c, { price: c * 1.01, color: '#ef5350', label: 'top' }], t: [{ t1: t[0], p1: c, t2: t[1], p2: c * 1.01, kind: 'trend' }, { t1: t[0], p1: c, t2: t[1], p2: c * 1.02, kind: 'ray', w: 2 }],
          f: [{ p1: c * .98, p2: c }], c: [{ t1: t[0], p1: c, t2: t[2], p2: c * 1.01, t3: t[1], p3: c * .99 }], r: [{ t1: t[0], p1: c, t2: t[1], p2: c * 1.01, color: '#26a69a' }], x: [{ t: t[0], p: c, text: 'note' }] };
        window.__check.set(m => { for (const k of Object.keys(m.draw)) m.draw[k] = { drawings: old } }) })()"#)?;
    p.reload()?;
    let old = p.drawn_soon(8)?;
    let n = p.drawn()?;
    p.ok(old, format!("drawings saved in the old shape are all read ({n} of 8)"));

    // replay
    p.press("#rplBtn")?;
    let r1 = p.js("JSON.stringify(window.__appChart.range())")?;
    nap(1.5);
    let (r2, hud) = (p.js("JSON.stringify(window.__appChart.range())")?, p.js("!!document.querySelector('.rplhud')")?);
    p.press("#rplBtn")?;
    let shut = p.js("!document.querySelector('.rplhud')")?;
    p.ok(hud == true && r1 != r2 && shut == true, format!("the replay runs and ends (shown {hud}, moved {}, closed {shut})", r1 != r2));

    // price alert: kept, deleted, refused out loud
    let at = p.spot(0.5, 0.45)?;
    p.press("#draw-alert")?;
    p.mouse(at)?;
    nap(0.8);
    let one = p.js("window.__check.mem().alerts")?;
    let list = p.text(".alerts")?;
    p.ok(one.as_array().is_some_and(|l| l.len() == 1) && (one[0]["dir"] == "above" || one[0]["dir"] == "below") && !list.is_empty(), format!("pressing a price sets an alert and lists it: {one}"));
    if p.js("!!document.querySelector('.alerts .adel')")? == true { p.press(".alerts .adel")? }
    nap(0.8);
    let n = p.num("window.__check.mem().alerts.length + document.querySelectorAll('.alerts .adel').length")?;
    p.ok(n == 0, format!("deleting the alert takes it off the list ({n} left)"));
    p.fail(&["^POST /api/price_alert"])?;
    p.esc()?;
    p.press("#draw-alert")?;
    p.mouse(at)?;
    let said = p.shows(".alerts.down", "made to fail", 6.0);
    p.ok(said, "an alert the server refuses says so beside the chart");
    p.fail(&[])?;
    p.esc()?;

    // backtest over the chart: whole range, not overwritten by the refresh, and back
    p.pick("Refresh", "5")?;
    nap(1.5);
    let live = p.bars()?;
    p.press("#srBtn")?;
    if p.t.until("document.querySelector('.srbox')", 120.0) {
        let (n, down) = (p.bars()?, p.text(".srbox.down")?);
        nap(7.0);
        let later = p.bars()?;
        p.ok(down.is_empty() && n > live && later == n, format!("the backtest lies over the chart with all its bars: {live} → {n}, {later} after a refresh {down}"));
    } else { p.ok(false, "the backtest overlay did not come within 120 s") }
    p.press("#srBtn")?;
    let back = p.t.until("!document.querySelector('.srbox') && document.querySelector('.cstatus').innerText.includes('bars')", 20.0);
    nap(3.0);
    let n = p.bars()?;
    p.ok(back && n <= live + 1100, format!("switching it off brings the live chart back ({n} bars)"));

    // live trades, the path inside a bar, a second symbol
    p.press("#tickBtn")?;
    let got = p.t.until("/[1-9][0-9]* trades/.test(document.querySelector('.tape')?.innerText ?? '')", 20.0);
    let tape = p.text(".tape")?.replace('\n', " ");
    p.ok(got, format!("live trades arrive from the exchange: '{}'", tape.chars().take(60).collect::<String>()));
    p.press("#tickBtn")?;
    p.press("#magBtn")?;
    p.mouse(at)?;
    let open = p.t.until("document.querySelector('#magbox canvas')", 10.0);
    p.esc()?;
    let shut = p.js("!document.querySelector('#magbox')")?;
    p.ok(open && shut == true, format!("the magnifier opens on a bar ({open}), Escape closes it ({shut})"));
    p.press("#magBtn")?;
    let other = p.js("[...document.querySelectorAll('select[aria-label=Compare] option')].map(o => o.value).find(Boolean) ?? ''")?;
    if let Some(c) = other.as_str().filter(|c| !c.is_empty()) {
        p.pick("Compare", c)?;
        nap(2.5);
        let e = p.text(".srbox.down")?;
        p.ok(e.is_empty(), format!("{c} is drawn beside it {e}"));
        p.pick("Compare", "")?;
    }

    // the new symbol's bars fail: the chart says whose bars are still there
    let next = if p.js("window.__appChart.sel().split('|')[2]")? == a.as_str() { &b } else { &a };
    p.fail(&[&format!("^GET /api/live/{strat}/{next}$")])?;
    p.pick("Symbol", next)?;
    let said = p.shows(".cstatus", "from the previous selection", 15.0);
    p.ok(said, "when the bars of a new symbol cannot be read, the chart says it still shows the ones before");
    p.fail(&[])?;
    nap(0.5);
    let back = p.t.until("document.querySelector('.cstatus').innerText.includes('bars') && !document.querySelector('.cstatus').innerText.includes('Failed')", 30.0);
    p.ok(back, "and it recovers by itself");

    // holdings
    p.js("[...document.querySelectorAll('.cdock .seg button')][0].click()")?;
    p.t.until("document.querySelector('.cdock tr.clickable') || document.querySelector('.cdock').innerText.includes('No open positions')", 20.0);      // neither = said below
    let rows = p.num("document.querySelectorAll('.cdock tr.clickable').length")?;
    if rows == 0 { skip("nothing is held, so pressing a holding could not be tried") } else {
        let c = p.text(".cdock tr.clickable td b")?;
        p.press(".cdock tr.clickable")?;
        let there = p.t.until(&format!("window.__appChart.sel().split('|')[2] === {} && document.querySelector('.cside .cpos')", json!(c)), 20.0);
        p.ok(there, format!("pressing the holding of {c} opens its chart with that holding beside it"));
    }
    p.js("[...document.querySelectorAll('.cdock .seg button')][0].click()")?;      // pressing a holding goes on to its trades
    nap(0.5);
    p.fail(&["^GET /api/tv/positions", "^GET /api/bot/live_state/"])?;
    let (dock, side) = (p.shows(".cdock", "Holdings refresh failed", 45.0), p.shows(".cside", "Could not read trades and holdings", 45.0));
    let (left, lie) = (p.num("document.querySelectorAll('.cdock tr.clickable').length")?, p.text(".cside")?.contains("No bot positions"));
    p.ok(dock && side && left == rows && !lie, format!("holdings that cannot be read are called unreadable, not none ({dock}, {side}), and the last list stays ({rows} → {left})"));
    p.reload()?;
    let said = p.shows(".cdock", "not read yet", 20.0);
    let d = p.text(".cdock")?;
    p.ok(said && !d.contains("No open positions") && !d.contains("Loading holdings"), "the same when the first reading fails");
    p.fail(&[])?;
    let back = p.t.until("!document.querySelector('.cdock').innerText.includes('Holdings refresh failed')", 45.0);
    p.ok(back, "and the list comes back");

    // two markets side by side
    if let Some((s, m)) = of(&|v| v["view"] == "split") {
        let c = coin(&m, 0)?;
        p.pick("Strategy", &s)?;
        p.t.until(&format!("[...document.querySelectorAll('select[aria-label=Symbol] option')].some(o => o.value === {})", json!(c)), 10.0);      // pick below fails when it is not there
        p.pick("Symbol", &c)?;
        let up = p.t.until(&format!("window.__appSplit && window.__appSplit.k().endsWith({}) && window.__appSplit.n() > 0", json!(format!("|{c}"))), 30.0);
        p.ok(up, format!("{s} {c}: two markets and their difference come up"));
        if up {
            nap(3.0);
            let locked = p.js("[...document.querySelectorAll('.ctool .seg button')].find(b => b.textContent === '4h')?.disabled ?? false")?;
            let n0 = p.num("window.__appSplit.n()")?;
            let mut n = n0;
            for _ in 0..10 { p.js("window.__appSplit.range(-50, 200)")?; nap(2.0); n = p.num("window.__appSplit.n()")?; if n > n0 { break } }      // one drag is ignored while bars are loading
            p.ok(n > n0 && locked == true, format!("dragging to the left end brings older bars ({n0} → {n}), the interval is fixed ({locked})"));
        }
    } else { skip("no running strategy with two markets") }

    let wrote = p.js("window.__check.refused")?;
    p.ok(wrote.as_array().is_some_and(Vec::is_empty), format!("the page tried to write nothing else: {wrote}"));
    let e = std::mem::take(&mut p.t.errs);
    p.ok(e.is_empty(), format!("no console or screen error {}", e.iter().take(4).cloned().collect::<Vec<_>>().join(" | ")));
    Ok(p.bad)
}
