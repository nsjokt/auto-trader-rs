//! Pine source → tokens. Indentation (4 spaces or a tab) is In and Out, the end of a line Nl. An indentation that is not a multiple of 4, and anything inside brackets, goes on from the line before.
use super::Fail;

#[derive(Clone, Debug, PartialEq)]
pub enum T { Num(f64, bool), Str(String), Color, Name(String), Op(&'static str), Nl, In, Out, End }
#[derive(Clone, Debug)]
pub struct Tok { pub t: T, pub line: u32 }

const OPS: [&str; 29] = [":=", "+=", "-=", "*=", "/=", "%=", "==", "!=", "<=", ">=", "=>", "+", "-", "*", "/", "%", "<", ">", "=", "?", ":", ".", ",", "(", ")", "[", "]", "{", "}"];

/// (version, tokens). Version = `//@version=`.
pub fn lex(src: &str) -> Result<(u32, Vec<Tok>), Fail> {
    let src = src.trim_start_matches('\u{feff}');      // otherwise a `//@version` on the first line is not seen
    let version = src.lines().find_map(|l| { let l = l.trim().strip_prefix("//")?.trim_start().strip_prefix("@version")?.trim_start().strip_prefix('=')?; l.trim().parse().ok() }).unwrap_or(1);
    let (mut out, mut depth, mut nest, mut open_str): (Vec<Tok>, usize, i32, Option<(char, String, u32)>) = (vec![], 0, 0, None);
    for (n, raw) in src.lines().enumerate() {
        let line = n as u32 + 1;
        let raw = raw.trim_start_matches('\u{feff}').replace(['\u{a0}', '\r'], " ");
        let c: Vec<char> = raw.chars().collect();
        let mut i = 0;
        if open_str.is_none() {
            let mut w = 0;
            while i < c.len() && (c[i] == ' ' || c[i] == '\t') { w += if c[i] == '\t' { 4 } else { 1 }; i += 1 }
            if i >= c.len() || c[i..].starts_with(&['/', '/']) { continue }
            if nest == 0 && (out.is_empty() || w % 4 == 0) {
                if !out.is_empty() { out.push(Tok { t: T::Nl, line: out[out.len() - 1].line }) }
                let d = w / 4;
                while depth < d { out.push(Tok { t: T::In, line }); depth += 1 }
                while depth > d { out.push(Tok { t: T::Out, line }); depth -= 1 }
            }
        } else { while i < c.len() && c[i].is_whitespace() { i += 1 } }      // text that runs over a line: the indentation of the next line is not part of it
        while i < c.len() || open_str.is_some() {
            if let Some((q, mut s, l0)) = open_str.take() {
                let mut done = false;
                while i < c.len() {
                    if c[i] == '\\' && i + 1 < c.len() { s.push(match c[i + 1] { 'n' => '\n', 't' => '\t', x => x }); i += 2; continue }
                    i += 1;
                    if c[i - 1] == q { done = true; break }
                    s.push(c[i - 1]);
                }
                if !done { open_str = Some((q, s, l0)); break }
                out.push(Tok { t: T::Str(s), line: l0 });
                continue;
            }
            let ch = c[i];
            if ch.is_whitespace() { i += 1; continue }
            if c[i..].starts_with(&['/', '/']) { break }
            if ch == '"' || ch == '\'' { open_str = Some((ch, String::new(), line)); i += 1; continue }
            let st = i;
            if ch == '#' && c[i + 1..].iter().take_while(|x| x.is_ascii_hexdigit()).count() >= 6 {
                i += 1 + c[i + 1..].iter().take_while(|x| x.is_ascii_hexdigit()).count();
                out.push(Tok { t: T::Color, line });
                continue;
            }
            if ch.is_ascii_digit() || ch == '.' && c.get(i + 1).is_some_and(|x| x.is_ascii_digit()) {
                while i < c.len() && c[i].is_ascii_digit() { i += 1 }
                let mut int = true;
                if i < c.len() && c[i] == '.' { int = false; i += 1; while i < c.len() && c[i].is_ascii_digit() { i += 1 } }
                if i < c.len() && (c[i] == 'e' || c[i] == 'E') {
                    let k = i + 1 + usize::from(matches!(c.get(i + 1), Some('+' | '-')));
                    if c.get(k).is_some_and(|x| x.is_ascii_digit()) { int = false; i = k; while i < c.len() && c[i].is_ascii_digit() { i += 1 } }
                }
                let s: String = c[st..i].iter().collect();
                out.push(Tok { t: T::Num(s.parse().map_err(|_| Fail::new(line, format!("number {s}")))?, int), line });
                continue;
            }
            if ch.is_ascii_alphabetic() || ch == '_' {
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') { i += 1 }
                out.push(Tok { t: T::Name(c[st..i].iter().collect()), line });
                continue;
            }
            let op = OPS.iter().find(|o| { let o: Vec<char> = o.chars().collect(); c[i..].starts_with(&o) }).ok_or_else(|| Fail::new(line, format!("unknown character {ch:?}")))?;
            i += op.len();
            nest += match *op { "(" | "[" => 1, ")" | "]" => -1, _ => 0 };
            out.push(Tok { t: T::Op(op), line });
        }
    }
    if let Some((_, _, l)) = open_str { return Err(Fail::new(l, "a quote that is not closed")) }
    if nest != 0 { return Err(Fail::new(out.last().map_or(0, |t| t.line), "the brackets do not pair up")) }
    let line = out.last().map_or(0, |t| t.line);
    out.push(Tok { t: T::Nl, line });
    for _ in 0..depth { out.push(Tok { t: T::Out, line }) }
    out.push(Tok { t: T::End, line });
    Ok((version, out))
}
