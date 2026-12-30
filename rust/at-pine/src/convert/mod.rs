//! Pine v5·v6 → Rust 변환기. 원문 → 토큰(lex) → 나무(parse) → 형·상태·읽고 쓰는 것이 붙은 문장(lower) → 판단에 닿는 것만 골라 코드(emit).
//! 판단 = strategy.* 주문과 plot·plotshape·plotchar·alertcondition 의 값. 거기 닿지 않는 그림·표·글은 버리고 목록을 남긴다.
//! 모르는 이름·문법·인자와, 버린 것의 값이 판단으로 흘러드는 것은 줄 번호와 까닭을 적고 거부한다.
mod emit;
mod lex;
mod lower;
mod parse;
mod table;

#[derive(Clone, Debug, PartialEq)]
pub struct Fail { pub line: u32, pub why: String }
impl Fail { pub fn new(line: u32, why: impl Into<String>) -> Fail { Fail { line, why: why.into() } } }
impl std::fmt::Display for Fail { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "line {}: {}", self.line, self.why) } }

#[derive(Debug)]
pub struct Out {
    pub code: String, pub version: u32, pub strategy: bool,
    pub plots: Vec<String>,
    /// 버린 것(이름·줄·까닭)과 원문과 다르게 고정한 것.
    pub dropped: Vec<String>,
    /// 입력 이름·형·기본값.
    pub inputs: Vec<(String, &'static str, String)>,
}
/// origin = 생성물 머리말에 적을 원문 이름.
pub fn convert(src: &str, origin: &str) -> Result<Out, Vec<Fail>> {
    let (version, toks) = lex::lex(src).map_err(|e| vec![e])?;
    if !(5..=6).contains(&version) { return Err(vec![Fail::new(1, format!("Pine v{version} — only v5 and v6 are converted"))]) }
    let tree = parse::parse(toks).map_err(|e| vec![e])?;
    let l = lower::lower(tree, version).map_err(|e| vec![e])?;
    emit::emit(l, origin)
}
/// Symbols the text names, one Fail each: a text in the symbol place of `request.*(…)` or `input.symbol(…)`, or one shaped like a ticker ("EXCHANGE:SYMBOL", "ABCUSDT").
/// It does not see a symbol put together while running or passed through a variable — a symbol asked for that way stops the run, because only the chart's own bars are given.
pub fn symbols(src: &str) -> Vec<Fail> {
    use lex::T;
    let Ok((_, t)) = lex::lex(src) else { return vec![] };      // convert refuses the same text and says why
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
