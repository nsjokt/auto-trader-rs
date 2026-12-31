//! The contract every market keeps (M108.1), checked by walking the one list — and the rule that nothing outside its files names a market.
use at_data::{calendar::DAY_MS, door::{Ask, Door, Gate, Turn}, store::Series, venue::{self, Kind, Place}};
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs, path::Path};

const TFS: [&str; 15] = ["1m", "3m", "5m", "15m", "30m", "1h", "2h", "4h", "6h", "8h", "12h", "1d", "3d", "1w", "1M"];
const T: i64 = 1_798_250_400_000;

/// (every bar answer, one bar in it) — with nothing in the bar that the reader does not need. A new market does not compile here until it brings its own.
fn sample(p: Place) -> (fn(Value) -> Value, Value) {
    match p {
        Place::BnPerp | Place::BnSpot => (|r| json!([r]), json!([1798156800000i64, "60.94", "61.5", "59.7", "59.94", "1234.5", 1798243199999i64, "74000.1", 99, "600.1", "36000.2", "0"])),
        Place::OkxPerp | Place::OkxSpot => (|r| json!({"code": "0", "data": [r]}), json!(["1798243200000", "1588.3", "1593.58", "1574.24", "1589.84", "1695116.64", "169511.664", "268896407.47076", "1"])),
        Place::Upbit => (|r| json!([r]), json!({"candle_date_time_utc": "2026-12-26T00:00:00", "opening_price": 2890.0, "high_price": 2900.0, "low_price": 2850.0, "trade_price": 2860.0, "candle_acc_trade_volume": 1.5e7})),
        Place::Us | Place::Kr => (|r| r, json!({"timestamp": [1798036200, 1798122600], "open": [1.0, 1.0], "high": [2.0, 2.0], "low": [1.0, 1.0], "close": [1.0, 2.0], "volume": [5, 5], "adjclose": [1.0, 2.0]})),
    }
}
/// (the second source's answer, the close it was asked for, that price). None = the market says it has no second source. A new market does not compile here until it says which.
fn second(p: Place) -> Option<(Value, i64, f64)> {
    match p {
        Place::Kr => Some((json!([{"localDateTime": "20261229153000", "currentPrice": 181100.0}]), 1_798_525_800_000, 181_100.0)),
        Place::Us => None,
        Place::BnPerp | Place::BnSpot | Place::OkxPerp | Place::OkxSpot | Place::Upbit => None,
    }
}
/// The bar with one thing taken out, once for each thing in it.
fn shifted(bar: &Value) -> Vec<Value> {
    match bar {
        Value::Array(a) => (0..a.len()).map(|i| { let mut a = a.clone(); a.remove(i); Value::Array(a) }).collect(),
        Value::Object(m) => m.keys().map(|k| { let mut m = m.clone(); m.remove(k); Value::Object(m) }).collect(),
        _ => panic!("{bar}"),
    }
}
/// The door must know the address: one it has no limit for never leaves.
fn leaves(url: &str) { assert!(!matches!(Gate::new(0.4).turn(&Ask::of(url.into()), T), Turn::No(_)), "{url}") }

#[test]
fn names_lead_to_one_market() {
    assert_eq!(Place::ALL.len(), 7);
    let (mut ids, mut folders, mut charts) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for p in Place::ALL.iter().copied() {
        let i = p.id();
        for base in ["BTC", "1000PEPE", "A"].map(String::from).into_iter().chain(p.more_chars().chars().map(|c| format!("BRK{c}B"))) { assert_eq!(venue::parse_id(&format!("{}:{}.{}", i.venue, i.name(&base), i.market)), Some((p, &base[..]))) }
        assert_eq!(venue::parse_id(&format!("{}:{}.{}", i.venue, i.name("a/b"), i.market)), None);
        assert!(ids.insert((i.venue, i.market)) && folders.insert(p.folder()), "{p:?}");
        assert!(p.symbol("BTC").contains("BTC") && p.registry_name("BTC").contains("BTC") && !p.calendar_id().is_empty());
        if let Some(x) = p.exchange() {
            assert!(charts.insert(x.chart_name()) && venue::by_chart_name(x.chart_name()) == Some(p), "{p:?}");
            assert_eq!(x.clock_of().exchange().unwrap().clock_of(), x.clock_of(), "{p:?}: a borrowed clock is its owner's");
        }
        // one door = one rest after a refusal: only exchange markets on one clock share it, or stock markets of one source
        for q in Place::ALL.iter().filter(|q| **q != p) { assert_eq!(p.door() == q.door(), match (p.kind(), q.kind()) { (Kind::Exchange(a), Kind::Exchange(b)) => a.clock_of() == b.clock_of(), (Kind::Stocks(_), Kind::Stocks(_)) => true, _ => false }, "{p:?} {q:?}") }
    }
}

#[test]
fn an_address_builds_for_everything_a_market_claims() {
    for p in Place::ALL.iter().copied() {
        let tfs: Vec<&str> = TFS.into_iter().filter(|tf| venue::has_tf(p, tf)).collect();
        assert!(!tfs.is_empty() && !venue::has_tf(p, "7m") && !venue::has_tf(p, ""), "{p:?}");
        let (v, m) = p.folder();
        assert!(!p.collects() || tfs.iter().any(|tf| Series::new(v, m, "BTC", tf).is_ok()), "{p:?}: nothing it collects can be stored");
        match p.kind() {
            Kind::Exchange(x) => {
                assert!(x.page() > 0);
                for tf in tfs {
                    for before in [None, Some(T)] { let u = venue::chart_url(p, "BTC", tf, before, 9).unwrap(); assert!(u.contains(&p.symbol("BTC")), "{u}"); leaves(&u) }
                    if !p.collects() || at_runtime::store::tf_ms(tf).is_err() { continue }
                    for since in [T, T - 100 * DAY_MS, 0] { let u = venue::bars_url(p, "BTC", tf, since, T).unwrap(); assert!(u.contains(&p.symbol("BTC")), "{u}"); leaves(&u) }
                }
                assert_eq!(venue::bars_url(p, "BTC", "1h", T, T).is_ok(), p.collects(), "{p:?}");
                let more = [x.clock().map(|f| f.0), x.prices().map(|f| f.0), x.day("BTC").map(|f| f.0), x.trades("BTC", 9).map(|f| f.0), x.listing("BTC").map(|f| f.0)];
                for u in more.iter().flatten() { leaves(u) }
                assert!(!p.collects() || x.clock_of().exchange().unwrap().clock().is_some() && x.listing("BTC").is_some(), "{p:?}: bars are stored by the exchange's clock, for symbols it lists");
            }
            Kind::Stocks(s) => {
                leaves(&s.source().url(&p.symbol("XLE"), T).unwrap());
                assert!(s.late_ms() > 0 && !s.country().is_empty() && s.currency().len() == 3 && !s.source().mark().is_empty());
                assert_eq!(s.second_source().is_some(), second(p).is_some(), "{p:?}");
                let Some(x) = s.second_source() else { continue };
                assert!(x.within > 0.0);
                let u = x.by.url("XLE", T);
                assert!(u.contains("XLE"), "{u}");
                leaves(&u);
                // it rests alone at the door, under its own name: a refusal there must not hold up what trading needs
                let d = Door::new(0.4, Box::new(|_, each| each(0, at_data::door::Raw { status: 429, retry_after: Some(600), ..Default::default() })), || T);
                assert!(d.one(Ask::of(u), 0).is_err());
                assert_eq!(d.status().iter().map(|x| (*x.0, x.1["resting"] == true)).collect::<Vec<_>>(), [(x.by.name(), true)]);
                assert!(Place::ALL.iter().all(|q| q.door() != x.by.name()) && d.free(&Ask::of("https://api.stock.naver.com/marketindex/exchange/FX_USDKRW".into())));
            }
        }
    }
}

#[test]
fn readers_refuse_empty_and_shifted_answers() {
    let nothing = [json!(null), json!({}), json!({"code": "1", "data": []}), json!({"code": -1, "msg": "no"})];
    for p in Place::ALL.iter().copied() {
        let (whole, bar) = sample(p);
        match p.kind() {
            Kind::Exchange(x) => {
                assert_eq!(x.read_bars(&whole(bar.clone()), false, 7).unwrap().len(), 1, "{p:?}");
                for b in shifted(&bar) { assert!(x.read_bars(&whole(b.clone()), true, 7).is_err(), "{p:?} {b}") }
                for v in &nothing {
                    assert!(x.read_bars(v, true, 7).is_err(), "{p:?} {v}");
                    if let Some((_, read)) = x.clock() { assert_eq!(read(v), None) }
                    if let Some((_, read)) = x.prices() { assert!(read(v).is_empty()) }
                    if let Some((_, read)) = x.day("BTC") { assert_eq!(read(v), None) }
                    if let Some((_, read)) = x.listing("BTC") { assert!(read(v).is_err()) }
                }
                if let Some((_, read)) = x.trades("BTC", 9) { assert_eq!(read(&whole(json!({})), 1.0), None) }
            }
            Kind::Stocks(s) => {
                let answer = |b: &Value, zone: &str, sym: &str| json!({"chart": {"error": null, "result": [{"meta": {"symbol": sym, "dataGranularity": "1d", "exchangeTimezoneName": zone}, "timestamp": b["timestamp"], "indicators": {"quote": [b], "adjclose": [{"adjclose": b["adjclose"]}]}}]}});
                let read = |v: &Value| s.source().read(s, "XLE", v).map(|d| d.days.len());
                let sym = p.symbol("XLE");
                assert_eq!(read(&answer(&bar, s.zone(), &sym)), Ok(2), "{p:?}");
                for b in shifted(&bar) { assert!(read(&answer(&b, s.zone(), &sym)).is_err(), "{p:?} {b}") }
                assert!(read(&answer(&bar, "Etc/UTC", &sym)).is_err() && read(&answer(&bar, s.zone(), "OTHER")).is_err());
                for v in &nothing { assert!(read(v).is_err(), "{p:?} {v}") }
                if let (Some(x), Some((v, close, price))) = (s.second_source(), second(p)) {
                    assert_eq!(x.by.read(&v, close), Ok(price), "{p:?}");
                    for b in shifted(&v[0]) { assert!(x.by.read(&json!([b]), close).is_err(), "{p:?} {b}") }
                    for off in [-DAY_MS, -60_000, 60_000, DAY_MS] { assert!(x.by.read(&v, close + off).is_err(), "{p:?} {off}") }
                    for v in nothing.iter().chain([&json!([]), &json!([v[0], v[0]])]) { assert!(x.by.read(v, close).is_err(), "{p:?} {v}") }
                }
            }
        }
    }
}

#[test]
fn a_calendar_agrees_with_itself() {
    let mut n = 0;
    for (p, c) in Place::ALL.iter().filter_map(|p| Some((p, p.stocks()?.calendar()))) {
        n += 1;
        assert!(c.known_to().is_none_or(|to| c.session(to + 1).is_none() && (to - 9..to).any(|d| c.session(d).is_some()) && c.days_left((to + 1) * DAY_MS + DAY_MS / 2) == Some(-1)), "{p:?}");
        let days: Vec<(i64, (i64, i64))> = (20_454..20_819).filter_map(|d| Some((d, c.session(d)?))).collect();      // 2026
        assert!((200..=262).contains(&days.len()), "{p:?} {}", days.len());
        for w in days.windows(2) {
            let ((d, (open, close)), (e, (next, _))) = (w[0], w[1]);
            let done = close + c.final_after();
            assert!(open < close && done < next && c.final_after() > 0, "{p:?} {d}");
            assert_eq!((c.day_of(open), c.day_of(close), c.last_done(done), c.next_open(open), c.is_open(open), c.is_open(close)), (d, d, d, next, true, false), "{p:?} {d}");
            assert!(c.last_done(done - 1) < d && c.last_done(next) == d && c.opens(open, next) == [open, next] && e > d);
        }
    }
    assert!(n > 0);
}

/// Where a line of shared code names a market: `Place::<name>` anywhere, and inside at-data also its strings, its country and its file.
fn named(path: &str, text: &str) -> Vec<String> {
    let mut words: Vec<String> = Place::ALL.iter().map(|p| format!("Place::{p:?}")).chain(["venue::Place::".into()]).collect();
    if path.starts_with("at-data/") {
        for p in Place::ALL {
            let i = p.id();
            words.extend([i.venue, p.folder().0, p.door(), p.calendar_id()].map(|w| format!("{w:?}")));
            if let Some(x) = p.exchange() { words.push(format!("{:?}", x.chart_name())) }
            if let Some(s) = p.stocks() { words.extend([s.country(), s.zone()].map(String::from)) }
        }
        words.extend(files(&src("at-data/src/venue")).iter().map(|f| format!("venue::{}", f.trim_end_matches(".rs").rsplit('/').next().unwrap())));
    }
    let whole = |l: &str, w: &str| l.match_indices(w).any(|(i, _)| !w.ends_with(|c: char| c.is_ascii_alphanumeric()) || !l[i + w.len()..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_'));
    let bad: BTreeSet<usize> = text.lines().enumerate().filter(|(_, l)| { let code = l.trim_start(); let code = if code.starts_with("//") { "" } else { code.split("      //").next().unwrap() }; words.iter().any(|w| whole(code, w)) }).map(|(i, _)| i + 1).collect();
    bad.into_iter().map(|n| format!("{path}:{n}")).collect()
}
fn src(p: &str) -> std::path::PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(p) }
fn files(d: &Path) -> Vec<String> {
    let mut out = vec![];
    for p in fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) { if p.is_dir() { out.extend(files(&p)) } else if p.extension().is_some_and(|x| x == "rs") { out.push(p.to_str().unwrap().into()) } }
    out
}

#[test]
fn only_its_own_file_names_a_market() {
    // door.rs = the published limits of each address · archive.rs = a job for one named data set, not a question put to every market
    let own = |f: &str| f == "at-data/src/venue.rs" || f.starts_with("at-data/src/venue/") || ["door.rs", "archive.rs"].iter().any(|x| f == format!("at-data/src/{x}"));
    let mut seen = vec![];
    let mut bad = vec![];
    for c in fs::read_dir(src("")).unwrap().map(|e| e.unwrap()).filter(|e| e.path().join("src").is_dir()) {
        let name = c.file_name().into_string().unwrap();
        for f in files(&c.path().join("src")) {
            let short = format!("{name}/src{}", f.split_once(&format!("{name}/src")).unwrap().1);
            if !own(&short) { bad.extend(named(&short, &fs::read_to_string(&f).unwrap())) }
            seen.push(short);
        }
    }
    for f in ["at-data/src/collect.rs", "at-data/src/price.rs", "at-data/src/http.rs", "at-data/src/equity.rs", "at-web/src/read_bars.rs", "at-data/src/venue/us.rs"] { assert!(seen.iter().any(|s| s == f), "{f} not read — the rule sees nothing") }
    assert!(bad.is_empty(), "a market is named outside its file — ask the list instead (rust/at-data/src/venue.rs):\n{}", bad.join("\n"));
    let bites = "if p == Place::Us {}\n// Place::Us\nlet a = 1;      // Place::Us\nmatch p { Place::Upbit => 1 }\nif x == \"okx\" {}\nPlace::ALL\n\"America/New_York\"\nuse crate::venue::us as cal;\nlet us = Place::UsX;\n";
    assert_eq!(named("at-data/src/x.rs", bites), ["at-data/src/x.rs:1", "at-data/src/x.rs:4", "at-data/src/x.rs:5", "at-data/src/x.rs:7", "at-data/src/x.rs:8"]);
    assert_eq!(named("at-web/src/x.rs", bites), ["at-web/src/x.rs:1", "at-web/src/x.rs:4"]);
}

/// Lines of at-data's shared code (all but venue/ and source/) that may name a provider or a country: (file, a piece of the line, why). None of them is about the daily bars.
const MAY_NAME: [(&str, &str, &str); 15] = [
    ("source.rs", "pub mod naver;", "the list of providers"), ("source.rs", "pub mod yahoo;", "the list of providers"),
    ("door.rs", "(\"query1.finance.yahoo.com\", p)", "the limit of an address is written where every limit is"), ("door.rs", "(\"api.stock.naver.com\", p)", "a limit"), ("door.rs", "(\"api.stock.naver.com\", \"marketindex", "a limit"),
    ("door.rs", "Yahoo always sends the whole history", "how long to wait after an answer of almost 1 MB"), ("door.rs", "const YAHOO_MAX_S", "the same"), ("door.rs", "a.url.contains(\"yahoo\")", "the same"),
    ("price.rs", "Dollar/won: Naver", "the exchange rate"), ("price.rs", "exchange rate, Naver failed", "the exchange rate"),
    ("archive.rs", "//! Data that cannot be had again once it has passed", "the archive of named data sets: intraday bars of US stocks and the dollar in won"), ("archive.rs", "Yahoo", "the archive"), ("archive.rs", "yahoo", "the archive"),
    ("archive.rs", "venue::us as cal", "the archive"), ("archive.rs", "LLM ledger of American stocks", "the archive"),
];
/// Lines (comments too) that name a provider or a country and have no reason to. used = the entries of MAY_NAME that were needed.
fn providers_named(file: &str, text: &str, used: &mut BTreeSet<usize>) -> Vec<String> {
    let stems = |d: &str| files(&src(d)).iter().map(|f| f.trim_end_matches(".rs").rsplit('/').next().unwrap().to_string()).collect::<Vec<_>>();
    let mut words: Vec<String> = stems("at-data/src/source").into_iter().chain(["야후", "네이버", "한국", "미국", "korea", "america"].map(String::from)).collect();
    for p in Place::ALL { if let Some(s) = p.stocks() { words.extend([format!("place::{p:?}"), format!("venue::{p:?}"), format!("{:?}", s.country()), s.zone().into(), format!("{:?}", p.calendar_id()), format!("{:?}", p.id().venue), format!("{:?}", p.folder().0)]) } }
    let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
    text.lines().enumerate().filter(|(_, l)| { let l = l.to_lowercase(); words.iter().any(|w| l.contains(w.as_str())) }).filter(|(_, l)| {
        let ok: Vec<usize> = MAY_NAME.iter().enumerate().filter(|(_, m)| m.0 == file && l.contains(m.1)).map(|x| x.0).collect();
        used.extend(&ok);
        ok.is_empty()
    }).map(|(i, l)| format!("{file}:{}: {}", i + 1, l.trim())).collect()
}
#[test]
fn shared_code_names_no_stock_provider_and_no_country() {
    let (mut used, mut bad, mut seen) = (BTreeSet::new(), vec![], 0);
    for f in fs::read_dir(src("at-data/src")).unwrap().map(|e| e.unwrap().path()).filter(|p| p.is_file()) {
        seen += 1;
        bad.extend(providers_named(f.file_name().unwrap().to_str().unwrap(), &fs::read_to_string(&f).unwrap(), &mut used));
    }
    assert!(seen > 15 && bad.is_empty(), "{seen} files read. Ask the market (Stocks::source, Stocks::country …) instead:\n{}", bad.join("\n"));
    let idle: Vec<_> = MAY_NAME.iter().enumerate().filter(|x| !used.contains(&x.0)).map(|x| x.1).collect();
    assert!(idle.is_empty(), "not needed any more, take them out: {idle:?}");
    let bites = "// from Yahoo\nlet u = \"https://finance.yahoo.com\";\nif c == \"KR\" {}\nuse crate::venue::kr;\nlet z = \"Asia/Seoul\";\nlet a = 1;\n// 네이버\n(\"api.stock.naver.com\", p)\nPlace::Us => 1\n";
    assert_eq!(providers_named("equity.rs", bites, &mut used).iter().map(|l| l.split(':').nth(1).unwrap()).collect::<Vec<_>>(), ["1", "2", "3", "4", "5", "7", "8", "9"]);
}
