//! Converter Pine v5, v6 or Python → Rust. Source → tokens (lex) → tree (parse; python for a .py file, the same tree) → statements with types, state, reads and writes (lower) → code of only what reaches a decision (emit).
//! Decision = strategy.* orders and the values of plot, plotshape, plotchar, alertcondition. Drawings, tables and texts that do not reach one are dropped and listed.
//! Unknown names, syntax or arguments, and a dropped value that flows into a decision, are refused with line number and reason.
mod emit;
mod lex;
mod lower;
mod parse;
mod python;
mod table;

#[derive(Clone, Debug, PartialEq)]
pub struct Fail { pub line: u32, pub why: String }
impl Fail { pub fn new(line: u32, why: impl Into<String>) -> Fail { Fail { line, why: why.into() } } }
impl std::fmt::Display for Fail { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "line {}: {}", self.line, self.why) } }

#[derive(Debug)]
pub struct Out {
    pub code: String, pub version: u32, pub strategy: bool,
    pub plots: Vec<String>,
    /// What was dropped (name, line, reason) and what was fixed differently from the source.
    pub dropped: Vec<String>,
    /// Name, type and default of the inputs.
    pub inputs: Vec<(String, &'static str, String)>,
}
/// Names of the functions a script can call, in the order of the table (what the model is told when it writes one).
pub fn known() -> Vec<&'static str> {
    let mut l: Vec<&str> = table::FNS.lines().filter_map(|l| l.split_once('|')).map(|x| x.0).collect();
    l.dedup();
    l
}
/// origin = the name of the source for the header of the output.
pub fn convert(src: &str, origin: &str) -> Result<Out, Vec<Fail>> { pine(src, origin, false) }
fn pine(src: &str, origin: &str, watch: bool) -> Result<Out, Vec<Fail>> {
    let (version, toks) = lex::lex(src).map_err(|e| vec![e])?;
    if !(5..=6).contains(&version) { return Err(vec![Fail::new(1, format!("Pine v{version} — only v5 and v6 are converted"))]) }
    let tree = parse::parse(toks).map_err(|e| vec![e])?;
    let l = lower::lower(tree, version, watch).map_err(|e| vec![e])?;
    emit::emit(l, origin)
}
pub fn is_python(file: &str) -> bool { file.ends_with(".py") }
/// The same for a file of the plug-in folder: its name says which language it is in.
pub fn convert_file(file: &str, src: &str, origin: &str) -> Result<Out, Vec<Fail>> { convert_as(file, src, origin, false) }
/// watch: the script also counts its conditions (`Script::watched`). It decides the same.
pub fn convert_as(file: &str, src: &str, origin: &str, watch: bool) -> Result<Out, Vec<Fail>> {
    if !is_python(file) { return pine(src, origin, watch) }
    let tree = python::lex(src).and_then(python::parse).map_err(|e| vec![e])?;
    emit::emit(lower::lower(tree, 6, watch).map_err(|e| vec![e])?, origin)
}
/// Symbols the text names, one Fail each: a text in the symbol place of `request.*(…)` or `input.symbol(…)`, or one shaped like a ticker ("EXCHANGE:SYMBOL", "ABCUSDT").
/// It does not see a symbol put together while running or passed through a variable — a symbol asked for that way stops the run, because only the chart's own bars are given.
pub fn symbols(file: &str, src: &str) -> Vec<Fail> {
    use lex::T;
    let Ok(t) = (if is_python(file) { python::lex(src) } else { lex::lex(src).map(|x| x.1) }) else { return vec![] };      // convert refuses the same text and says why
    let word = |k: Option<usize>| match k.and_then(|k| t.get(k)).map(|x| &x.t) { Some(T::Name(n)) => n.as_str(), _ => "" };
    let (mut open, mut out): (Vec<(String, usize, &str)>, Vec<Fail>) = (vec![], vec![]);      // the brackets we stand in: called name, argument number, argument name
    for (i, x) in t.iter().enumerate() {
        match &x.t {
            T::Op("(" | "[") => open.push((format!("{}.{}", word(i.checked_sub(3)), word(i.checked_sub(1))), 0, "")),
            T::Op(")" | "]") => { open.pop(); }
            T::Op(",") => if let Some(c) = open.last_mut() { (c.1, c.2) = (c.1 + 1, "") },
            T::Op("=") => if let Some(c) = open.last_mut() { c.2 = word(i.checked_sub(1)) },
            T::Str(s) => {
                let place = open.iter().any(|(f, n, key)| (f.starts_with("request.") || f == "input.symbol") && if key.is_empty() { *n == 0 } else { ["symbol", "defval"].contains(key) });
                if place && !s.is_empty() || ticker(s) { out.push(Fail::new(x.line, format!("names the symbol {s:?} — a strategy file names no symbol (symbols come from the config)"))) }
            }
            _ => {}
        }
    }
    out
}
fn ticker(s: &str) -> bool {
    let caps = |s: &str| s.len() > 1 && s.bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || b"._!".contains(&c));
    let name = |s: &str| caps(s) && s.bytes().any(|c| c.is_ascii_uppercase());
    match s.split_once(':') { Some((a, b)) => name(a) && (name(b) || caps(b) && b.len() > 4), None => name(s) && ["USDT", "USDC", "USD", "KRW", "USDT.P"].iter().any(|q| s.strip_suffix(q).is_some_and(|b| b.len() > 1)) }
}
