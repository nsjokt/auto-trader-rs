//! TradingView 공개 소스 받기 — 통신 없이 페이지 모양만으로. 모양은 옛 받기 도구(보관 가지 scripts/tv_fetch_source.py)가 적어 둔 것(소스가 두 번 감싼 JSON 문자열)을 손으로 만든 것이다.
use at_lab::fetch::{save, slug, source};
use serde_json::json;
use std::cell::RefCell;

const SRC: &str = "// License: MPL 2.0\n// © someone\n\n//@version=6\nindicator(\"A \\\"quoted\\\" name\", overlay=true)\nx = ta.sma(close, 20) // \\ back\tslash, 한글\nplot(x, \"x\")\n";
/// 소스를 담은 페이지. deep = JSON 문자열로 몇 번 감쌌나.
fn page(src: &str, deep: usize) -> String {
    let mut s = json!({"id": 1, "tree": src, "next": "\"tail\""}).to_string();
    for _ in 1..deep { s = format!("[1,{}]", serde_json::to_string(&s).unwrap()) }
    format!("<html><meta name=\"description\" content=\"a //@version=5 snippet\"><script>self.push({s})</script></html>")
}

#[test]
fn the_whole_source_comes_out_as_written() {
    for deep in 1..=3 { assert_eq!(source(&page(SRC, deep)).unwrap(), SRC, "depth {deep}") }
    assert_eq!(source(&page(&SRC.replace('\n', "\r\n"), 2)).unwrap(), SRC);
    let end = format!("{SRC}// ends with \\");
    assert_eq!(source(&page(&end, 2)).unwrap(), end);
    // 같은 소스가 두 번 실린 것은 하나, 설명에 섞인 조각은 소스가 아니다
    let note = "Use it like this:\n//@version=6\nindicator(\"x\")\nand enjoy";
    assert_eq!(source(&(page(SRC, 2) + &page(note, 2) + &page(SRC, 1))).unwrap(), SRC);
}

#[test]
fn a_page_without_an_open_source_is_refused() {
    let no = |h: &str| source(h).unwrap_err();
    for h in ["", "<html>protected script</html>", &page("Use it like this:\n//@version=6\nindicator(\"x\")", 2), &page("//@version=6\n// a piece without a declaration", 2)] { assert!(no(h).contains("not received") && no(h).contains("protected"), "{h}") }
    let cut = page(SRC, 2);
    assert!(no(&cut[..cut.find("plot(").unwrap()]).contains("not received"), "half a source of a cut page");
    assert!(no(&(page(SRC, 2) + &page(&SRC.replace("20", "21"), 2))).contains("two or more"));
}

#[test]
fn only_script_pages_of_the_site() {
    assert_eq!(slug("https://kr.tradingview.com/script/AbCd1234-Some-Name/?x=1#y").unwrap(), "AbCd1234-Some-Name");
    assert_eq!(slug("https://tradingview.com/script/AbCd1234").unwrap(), "AbCd1234");
    for u in ["http://www.tradingview.com/script/a/", "https://eviltradingview.com/script/a/", "https://www.tradingview.com.evil.io/script/a/", "https://www.tradingview.com/scripts/a/", "https://www.tradingview.com/script/", "https://www.tradingview.com/script/../accounts", "https://www.tradingview.com/script/a\"b/"] { assert!(slug(u).is_err(), "{u}") }
}

#[test]
fn an_answer_is_saved_only_when_it_holds_the_source() {
    let d = std::env::temp_dir().join(format!("at-lab-fetch-{}", std::process::id()));
    let asked = RefCell::new(vec![]);
    let go = |code: u16, body: String| save(&d, "Ab-Cd", &|u: &str| { asked.borrow_mut().push(u.to_string()); Ok((code, body.clone())) });
    assert!(go(404, page(SRC, 2)).unwrap_err().contains("HTTP 404"));
    assert!(go(200, "<html></html>".into()).unwrap_err().contains("not received"));                    // 200 인데 소스가 없음
    assert!(!d.join("results/pine/Ab-Cd.pine").exists());
    assert!(save(&d, "Ab-Cd", &|_: &str| Err("not reachable".into())).unwrap_err().contains("not reachable"));
    let t0 = std::time::Instant::now();
    assert_eq!(std::fs::read_to_string(go(200, page(SRC, 2)).unwrap()).unwrap(), SRC);
    assert!(t0.elapsed().as_secs_f64() >= 2.0);
    assert_eq!(asked.borrow().as_slice(), ["https://www.tradingview.com/script/Ab-Cd/"; 3]);      // 페이지 한 장뿐
    std::fs::remove_dir_all(d).unwrap();
}
