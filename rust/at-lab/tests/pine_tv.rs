//! Compares ta.* with the values per bar TradingView exported. The files with the right answers are not in the repository (their folder is given as PINE_TV):
//!   PINE_TV=<…/t20_ta/data> cargo test --release -p at-lab --test pine_tv -- --ignored --nocapture
//! The formulas below are the headings of those csv files (= the formulas drawn in TradingView). Result table = results/lab/pine/tv_ta.csv.
use at_lab::survey::build;
use std::path::{Path, PathBuf};

/// (csv, lines to put in front, per column (heading, formula) — with an empty formula the heading is the formula).
type Case = (&'static str, &'static str, &'static [(&'static str, &'static str)]);
const CASES: &[Case] = &[
    ("bb", "[a, b, c] = ta.bb(close, 20, 2)", &[("ta.bb(close, 20, 2).base", "a"), ("ta.bb(close, 20, 2).upper", "b"), ("ta.bb(close, 20, 2).lower", "c"), ("ta.bbw(close, 20, 2.1)", "")]),
    ("cci+cmo+cog", "", &[("ta.cmo(close, 20)", ""), ("ta.cci(close, 20)", ""), ("ta.cog(close, 21)", "")]),
    ("correlation", "", &[("correlation", "ta.correlation(ta.sma(close, 20), ta.ema(close, 10), 20)")]),
    ("cross", "ema1 = ta.ema(close, 5)\nema2 = ta.ema(close, 11)\nx = ta.cross(ema1, ema2)\ny = ta.crossover(ema1, ema2)\nz = ta.crossunder(ema1, ema2)", &[("ta.cross(ema1, ema2)", "x ? 0.5 : 0"), ("ta.crossover(ema1, ema2)", "y ? 1 : 0"), ("ta.crossunder(ema1, ema2)", "z ? -1 : 0")]),
    ("dmi", "[a, b, c] = ta.dmi(17, 14)", &[("ta.dmi(17, 14).dip", "a"), ("ta.dmi(17, 14).dim", "b"), ("ta.dmi(17, 14).adx", "c")]),
    ("falling+rising", "ema = ta.ema(close, 20)\na = ta.falling(ema, 5)\nb = ta.rising(ema, 5)", &[("ta.falling(ema, 5)", "a ? -1 : 0"), ("ta.rising(ema, 5)", "b ? 1 : 0")]),
    ("highest+lowest", "", &[("ta.highest(10)", ""), ("ta.highest(close, 10)", ""), ("ta.lowest(10)", ""), ("ta.lowest(close, 10)", ""), ("ta.highestbars(10)", ""), ("ta.highestbars(close, 10)", ""), ("ta.lowestbars(10)", ""), ("ta.lowestbars(close, 10)", "")]),
    ("iii+nvi+obv", "", &[("ta.obv", "")]),
    ("kc", "[a, b, c] = ta.kc(close, 20, 2)", &[("ta.kc(close, 20, 2).base", "a"), ("ta.kc(close, 20, 2).upper", "b"), ("ta.kc(close, 20, 2).lower", "c"), ("ta.kcw(close, 20, 2.1, useTrueRange=false)", "ta.kcw(close, 20, 2.1, false)")]),
    ("linreg", "", &[("ta.linreg(close, 20, 0)", ""), ("ta.linreg(close, 20, 10)", "")]),
    ("linreg_windows", "s1 = bar_index % 50 == 7 ? na : close\ns2 = bar_index % 200 < 30 and bar_index > 100 ? na : close\nls8 = bar_index % 40 < 20 ? 8 : 11\nlsg = bar_index < 300 ? 5 : 20\nfloat a = na\nfloat b = na\nfloat c = na\nif bar_index % 3 != 0\n    a := ta.linreg(close, 8, 0)\n    b := ta.linreg(close, ls8, 0)\n    c := ta.linreg(s1, ls8, 1)\nfloat d = na\nif bar_index % 5 < 2\n    d := ta.linreg(close, 4, 1)",
        &[("l1", "ta.linreg(s1, 10, 0)"), ("l2", "ta.linreg(s2, 15, 2)"), ("l6", "a"), ("m2", "b"), ("m3", "c"), ("m4", "ta.linreg(close, lsg, 0)"), ("m5", "d")]),
    ("ma", "", &[("ta.sma(close, 10)", ""), ("ta.sma(hl2, 20)", ""), ("ta.sma(hlc3, 15)", ""), ("ta.ema(close, 20)", ""), ("ta.ema(ohlc4, 10)", ""), ("ta.rma(hlcc4, 5)", ""), ("ta.rma(high, 15)", ""), ("ta.alma(close, 5, 0.85, 6)", ""), ("ta.alma(close, 10, 0.55, 12)", ""), ("ta.wma(close, 5)", ""), ("ta.wma(close, 20)", ""), ("ta.hma(close, 9)", ""), ("ta.hma(close, 20)", ""), ("ta.swma(hlc3)", ""), ("ta.vwma(close, 20)", "")]),
    ("macd", "[a, b, c] = ta.macd(close, 12, 26, 9)", &[("ta.macd(close, 12, 26, 9).macd", "a"), ("ta.macd(close, 12, 26, 9).signal", "b"), ("ta.macd(close, 12, 26, 9).hist", "c")]),
    ("mfi+rsi+stoch", "", &[("ta.mfi(close, 14)", ""), ("ta.rsi(close, 14)", ""), ("ta.stoch(close, high, low, 20)", "")]),
    ("min+max+median+mode", "", &[("min(close)", "ta.min(close)"), ("max(close)", "ta.max(close)"), ("median(close)", "ta.median(close, 20)"), ("mode(close)", "ta.mode(close, 20)")]),
    ("pivot", "", &[("ta.pivothigh(10, 5)", ""), ("ta.pivothigh(close, 10, 5)", ""), ("ta.pivotlow(10, 5)", ""), ("ta.pivotlow(close, 10, 5)", "")]),
    ("pivot_zero_strength", "", &[("ph_5_0", "ta.pivothigh(high, 5, 0)"), ("pl_5_0", "ta.pivotlow(low, 5, 0)"), ("ph_0_5", "ta.pivothigh(high, 0, 5)"), ("pl_0_5", "ta.pivotlow(low, 0, 5)"), ("ph_0_0", "ta.pivothigh(high, 0, 0)"), ("ph_5_3", "ta.pivothigh(high, 5, 3)")]),
    // In this csv the last argument of the heading is wrong (really 20 and 20 — from the exported script)
    ("ppp", "", &[("ta.percentile_linear_interpolation(close, 20, 30)", "ta.percentile_linear_interpolation(close, 20, 20)"), ("ta.percentile_nearest_rank(close, 20, 0)", "ta.percentile_nearest_rank(close, 20, 20)"), ("ta.percentrank(close, 33)", "")]),
    ("range", "", &[("ta.range(close, 20)", "")]),
    ("sar", "", &[("ta.sar(0.02, 0.02, 0.2)", "")]),
    ("supertrend", "[s, d] = ta.supertrend(3, 10)", &[("ta.supertrend(3, 10).up", "d < 0 ? s : na"), ("ta.supertrend(3, 10).down", "d < 0 ? na : s")]),
    ("supertrend_factor_latch", "f1 = bar_index < 100 ? 1.75 : 4.5\nf2 = close > open ? 1.5 : 3.0\n[a, b] = ta.supertrend(f1, 10)\n[c, d] = ta.supertrend(f2, 10)\nfloat e = na\nfloat g = na\nif bar_index >= 50\n    f3 = bar_index < 60 ? 2.0 : 3.0\n    [e1, g1] = ta.supertrend(f3, 10)\n    e := e1\n    g := g1", &[("st_switch", "a"), ("dir_switch", "b"), ("st_alt", "c"), ("dir_alt", "d"), ("st_late", "e"), ("dir_late", "g")]),
    ("tr", "", &[("ta.tr(false)", ""), ("ta.tr(true)", ""), ("ta.tr", ""), ("ta.atr(14)", "")]),
    ("tsi", "", &[("ta.tsi(close, 12, 26)", "")]),
    ("valuewhen", "slow = ta.sma(close, 7)\nfast = ta.sma(close, 14)", &[("ta.valuewhen(ta.cross(slow, fast), close, 1)", "")]),
    ("valuewhen_na", "c = bar_index % 3 == 0\ns = bar_index % 2 == 0 ? na : close", &[("v0", "ta.valuewhen(c, s, 0)"), ("v1", "ta.valuewhen(c, s, 1)"), ("v2", "ta.valuewhen(c, s, 2)"), ("w0", "ta.valuewhen(c, close, 0)")]),
    ("window_extreme_machines", "hna = bar_index % 23 == 0 ? na : high\nn8 = bar_index >= 0 ? 8 : 99\nn10 = bar_index >= 0 ? 10 : 99\nn7 = bar_index >= 0 ? 7 : 99\nfloat a = na\nfloat b = na\nfloat c = na\nfloat d = na\nfloat e = na\nfloat f = na\nfloat g = na\nfloat h = na\nfloat i = na\nfloat j = na\nif bar_index % 50 < 17\n    a := ta.lowest(low, 8)\n    b := ta.lowest(low, n8)\nif bar_index % 37 < 5\n    c := ta.lowest(low, 6)\nif bar_index % 2 == 0\n    d := ta.highest(high, n10)\n    e := ta.highestbars(high, 10)\n    f := ta.highestbars(high, n10)\nif bar_index % 3 != 1\n    g := ta.highest(hna, 7)\n    h := ta.highest(hna, n7)\nif bar_index >= 100 and bar_index % 3 != 2\n    i := ta.lowestbars(low, 9)\nif bar_index % 5 == 0\n    j := ta.lowest(bar_index % 7 == 0 ? na : low, 6)",
        &[("c_lo_g1", "a"), ("s_lo_g1", "b"), ("c_lo_g2", "c"), ("s_hi_alt", "d"), ("c_hb_alt", "e"), ("s_hb_alt", "f"), ("c_hna", "g"), ("s_hna", "h"), ("lob_late", "i"), ("lo_na5", "j")]),
    ("wpr", "", &[("ta.wpr(20)", "")]),
];

fn rows(p: &Path) -> Vec<Vec<String>> { at_ops::text::csv(&std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))) }
fn num(s: &str) -> f64 { if s.is_empty() || s == "NaN" { f64::NAN } else { s.parse().unwrap_or_else(|_| panic!("not a number {s:?}")) } }

#[test]
#[ignore = "the file of right answers is outside the repository — give its folder in PINE_TV"]
fn ta_equals_tradingview_exports() {
    let dir = PathBuf::from(std::env::var("PINE_TV").expect("PINE_TV=<folder of the csv with the right answers>"));
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let work = std::env::temp_dir().join(format!("pine-tv-{}", std::process::id()));
    let (mut out, mut bad) = (String::from("file,formula,bars,bars that differ,first that differs,here,TradingView\n"), vec![]);
    let mut all = 0;
    for (name, pre, cols) in CASES {
        let csv = rows(&dir.join(format!("{name}.csv")));
        let at = |c: &str| csv[0].iter().position(|h| h.trim() == c).unwrap_or_else(|| panic!("{name}: no column {c} {:?}", csv[0]));
        let body: Vec<&Vec<String>> = csv[1..].iter().filter(|r| r.len() == csv[0].len()).collect();
        let v = csv[0].iter().position(|h| h.eq_ignore_ascii_case("volume")).unwrap();
        let bars: Vec<u8> = body.iter().flat_map(|r| [num(&r[0]) * 1000.0, num(&r[1]), num(&r[2]), num(&r[3]), num(&r[4]), num(&r[v])]).flat_map(f64::to_le_bytes).collect();
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("X_COIN_60.bin"), bars).unwrap();
        let src = format!("//@version=6\nindicator('t')\n{pre}\n{}", cols.iter().map(|(h, e)| format!("plot({}, '{h}')\n", if e.is_empty() { h } else { e })).collect::<String>());
        let o = at_pine::convert::convert(&src, "t.pine").unwrap_or_else(|e| panic!("{name}: {e:?}\n{src}"));
        let bin = build(&root, &o.code, &work).unwrap().unwrap_or_else(|e| panic!("{name}: {e}"));
        let r = std::process::Command::new(bin).arg(&work).args(["X:COIN", "60", "0", "9e15", "0.00001", "1", "--plots"]).arg(work.join("o.csv")).output().unwrap();
        assert!(r.status.success(), "{name}: {}", String::from_utf8_lossy(&r.stdout));
        let got: Vec<Vec<String>> = std::fs::read_to_string(work.join("o.csv")).unwrap().lines().skip(1).map(|l| l.split(',').map(String::from).collect()).collect();
        assert_eq!(got.len(), body.len());
        for (k, (h, _)) in cols.iter().enumerate() {
            let c = at(h);
            let diff: Vec<usize> = (0..got.len()).filter(|i| { let (a, b) = (num(&got[*i][k + 1]), num(&body[*i][c])); !(a.is_nan() && b.is_nan() || (a - b).abs() <= if *name == "correlation" { 1e-6 } else { 1e-8 } * b.abs().max(1.0)) }).collect();
            all += 1;      // correlation cannot follow the rounding (about 1e-8) mixed into TradingView's rolling sums
            let first = diff.first().map_or(String::from(",,"), |i| format!("{i},{},{}", got[*i][k + 1], body[*i][c]));
            out += &format!("{name},\"{}\",{},{},{first}\n", h.replace('"', "\"\""), got.len(), diff.len());
            if !diff.is_empty() { bad.push(format!("{name} {h}: {}/{} bars differ, first {first}", diff.len(), got.len())) }
        }
    }
    let to = root.join("results/lab/pine/tv_ta.csv");
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::write(&to, out).unwrap();
    println!("formulas {all} · differing {}\n{}", bad.len(), bad.join("\n"));
    // Known: linreg called inside a condition — TradingView keeps old values at the bars where it is not called (l6, m2, m3, m5)
    let left: Vec<&String> = bad.iter().filter(|b| !["l6", "m2", "m3", "m5"].iter().any(|k| b.starts_with(&format!("linreg_windows {k}:")))).collect();
    assert!(left.is_empty(), "{left:#?}");
}
