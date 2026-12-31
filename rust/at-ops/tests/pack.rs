//! M106: a language pack's `server` part names the texts as the Rust programs (and the event list in config/) write them. A reworded message leaves its entry behind — found here.
use std::{collections::HashSet, fs, path::{Path, PathBuf}};

/// String literals of Rust source, escapes undone, comments skipped.
fn literals(src: &str) -> Vec<String> {
    let (b, mut i, mut out) = (src.as_bytes(), 0, vec![]);
    while i < b.len() {
        match b[i] {
            b'/' if src[i..].starts_with("//") => i += src[i..].find('\n').unwrap_or(b.len() - i),
            b'\'' if b.get(i + 1) == Some(&b'\\') => i += 2 + src[i + 3..].find('\'').unwrap() + 2,      // '\n', '\''
            b'\'' if b.get(i + 2) == Some(&b'\'') => i += 3,      // '"' (a lifetime has no closing quote there)
            b'r' if (i == 0 || !b[i - 1].is_ascii_alphanumeric()) && src[i + 1..].trim_start_matches('#').starts_with('"') => {
                let n = src[i + 1..].len() - src[i + 1..].trim_start_matches('#').len();
                let (from, end) = (i + n + 2, format!("\"{}", "#".repeat(n)));
                let to = from + src[from..].find(&end).unwrap();
                out.push(src[from..to].to_string()); i = to + end.len();
            }
            b'"' => {
                let (mut s, mut c) = (String::new(), src[i + 1..].char_indices());
                loop {
                    let (at, x) = c.next().expect("a string that never ends");
                    if x == '"' { i += at + 2; break }
                    if x != '\\' { s.push(x); continue }
                    match c.next().unwrap().1 {
                        'n' => s.push('\n'), 't' => s.push('\t'), 'r' => s.push('\r'), '0' => s.push('\0'),
                        '\n' => { let rest = c.as_str(); let skip = rest.len() - rest.trim_start().len(); c = rest[skip..].char_indices(); i = src.len() - rest.len() + skip - 1 }
                        'u' => { let h: String = c.by_ref().map(|x| x.1).skip(1).take_while(|&x| x != '}').collect(); s.push(char::from_u32(u32::from_str_radix(&h, 16).unwrap()).unwrap()) }
                        y => s.push(y),
                    }
                }
                out.push(s);
            }
            _ => i += 1,
        }
    }
    out
}

/// The texts of a page — between its tags and in its attributes — with its `@name@` places as slots.
fn page_texts(page: &str) -> Vec<String> {
    page.split(['<', '>', '"']).map(|t| t.replace("&amp;", "&").split('@').enumerate().map(|(i, x)| if i % 2 == 0 { x } else { "{}" }).collect::<String>().trim().to_string()).filter(|t| !t.is_empty()).collect()
}

/// Every slot becomes `{}`: `{x:.2}` of a format string (`{{` = a brace) and `{1}` of a pack.
fn plain(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find('{') {
        out += &rest[..i]; rest = &rest[i + 1..];
        if let Some(r) = rest.strip_prefix('{') { out.push('\u{1}'); rest = r; continue }
        match rest.find('}') { Some(j) => { out += "{}"; rest = &rest[j + 1..] } None => out.push('{') }
    }
    (out + rest).replace("}}", "}").replace('\u{1}', "{").replace("{}{}", "{}")      // two slots that touch are one to a pack
}

/// The keys of the `server` part of a pack file (`'english': 'own',` one per line).
fn keys(pack: &str, private: bool) -> Vec<String> {
    let body = if private { pack } else { pack.split_once("\n  server: {").map_or("", |x| x.1).split("\n  },").next().unwrap() };
    body.lines().map(str::trim).filter(|l| l.starts_with('\'')).map(|l| {
        let mut s = String::new(); let mut c = l[1..].chars();
        loop { match c.next().expect("a key that never ends") { '\'' => break s, '\\' => match c.next().unwrap() { 'n' => s.push('\n'), x => s.push(x) }, x => s.push(x) } }
    }).collect()
}

/// The keys no literal holds — as a whole, or as a piece between the joints at which the screens take a text apart (`JOINTS` of webapp/src/i18n/index.ts) or in SQL quotes.
fn stale(keys: &[String], literals: &[String]) -> Vec<String> {
    const ENDS: [&str; 8] = ["\n", " · ", " — ", " | ", "; ", ": ", ", ", "'"];
    let all: Vec<String> = literals.iter().map(|l| plain(l)).filter(|l| l.contains(|c: char| c.is_alphabetic())).collect();
    let whole: HashSet<&str> = all.iter().map(|l| l.trim()).collect();
    keys.iter().filter(|k| {
        let k = plain(k);
        !whole.contains(k.as_str()) && !all.iter().any(|l| l.match_indices(&k).any(|(i, _)| {
            let (a, b) = (l[..i].trim_start(), l[i + k.len()..].trim_end());
            (a.is_empty() || ENDS.iter().any(|e| l[..i].ends_with(e))) && (b.is_empty() || ENDS.iter().any(|e| l[i + k.len()..].starts_with(e)))
        }))
    }).cloned().collect()
}

fn files(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let p = e.unwrap().path();
        if p.is_dir() { files(&p, ext, out) } else if p.extension().is_some_and(|x| x == ext) { out.push(p) }
    }
}

#[test]
fn every_server_text_of_a_pack_is_still_written_by_a_program() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut rs = vec![];
    for c in fs::read_dir(root.join("rust")).unwrap() { let src = c.unwrap().path().join("src"); if src.is_dir() { files(&src, "rs", &mut rs) } }
    let mut lits: Vec<String> = rs.iter().flat_map(|p| literals(&fs::read_to_string(p).unwrap())).collect();
    lits.push(fs::read_to_string(root.join("rust/at-ops/src/settle/page.html")).unwrap());
    let events = at_runtime::yaml::read(&root.join("config/market_events.yaml")).unwrap();      // the calendar card shows the titles written there as they are
    lits.extend(events["events"].as_array().unwrap().iter().map(|e| e["title"].as_str().unwrap().to_string()));
    let shown: Vec<String> = lits.iter().filter(|l| l.contains(['<', '"'])).flat_map(|l| page_texts(l)).collect();
    lits.extend(shown);
    assert!(rs.len() > 50 && lits.len() > 5000, "{} files, {} texts", rs.len(), lits.len());
    let mut packs = vec![];
    files(&root.join("webapp/src/i18n/locales"), "ts", &mut packs);
    let own = root.join("webapp/src/private/locales");      // the public copy has no private part
    if own.exists() { files(&own, "ts", &mut packs) }
    let (mut n, mut bad) = (0, vec![]);
    for p in &packs {
        let k = keys(&fs::read_to_string(p).unwrap(), p.starts_with(&own));
        n += k.len(); bad.extend(stale(&k, &lits).into_iter().map(|k| format!("{}: {k}", p.file_name().unwrap().to_string_lossy())));
    }
    assert!(n > 500, "only {n} server texts read from {} packs", packs.len());
    assert!(bad.is_empty(), "{} entries match no text of the programs — reworded or gone; bring the pack in line:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn a_reworded_text_is_found() {
    let src = r##"
        // "only in a comment"
        let q = '"'; let e = '\''; fn f<'a>(x: &'a str) {}
        a(format!("no price for {sym} — {:.2} left", x)); b("have {}{more}"); b("late \
           by a line"); c(r#"SELECT 'not applied' FROM "t""#); d("{{\"k\": {v}}}"); e("caf\u{e9} \"x\"\n");
    "##;
    let l = literals(src);
    assert_eq!(l, ["no price for {sym} — {:.2} left", "have {}{more}", "late by a line", "SELECT 'not applied' FROM \"t\"", "{{\"k\": {v}}}", "café \"x\"\n"]);
    assert_eq!(page_texts("<p a=\"b\">P&amp;L of @day@ · @x@</p>\n<b>c</b>"), ["p a=", "b", "P&L of {} · {}", "/p", "b", "c", "/b"]);
    let k = |s: &[&str]| s.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let good = k(&["no price for {1} — {2} left", "no price for {1}", "{1} left", "have {1}", "late by a line", "not applied", "café \"x\""]);
    assert_eq!(stale(&good, &l), Vec::<String>::new());
    let bad = k(&["no price for {1} — {2}", "price for {1}", "only in a comment", "late by a", "no price of {1}"]);
    assert_eq!(stale(&bad, &l), bad);
    assert_eq!(keys("x\n  text: {\n    'a': 'b',\n  },\n  server: {\n    // c\n    'it\\'s {1}': 'z',\n  },\n};", false), ["it's {1}"]);
    assert_eq!(keys("const ko = {\n  'p {1}': 'z',\n};", true), ["p {1}"]);
}
