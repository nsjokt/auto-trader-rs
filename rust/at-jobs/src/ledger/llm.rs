//! Calling a model — Opus of the claude subscription first (12-26 user instructions 'LLM judgements by Opus' and 'Opus 5.6'; before that Gemini), on failure or a used-up limit Sonnet of the same subscription. Which model decided is kept in `llm` of the answer.
use super::js::{self, J};
use crate::brief::{cli, tail};
use crate::{obj, Res};
use std::time::Duration;

pub const SONNET: &str = "claude-sonnet-5-5";
const LIMIT: Duration = Duration::from_secs(960);      // a judgement that took over 15 minutes is void anyway

pub fn claude(bin: &str, prompt: &str, model: &str, schema: &str) -> Res<J> {
    let (out, err) = cli(bin, &["-p", prompt, "--model", model, "--output-format", "json", "--tools", "", "--no-session-persistence", "--setting-sources", "", "--json-schema", schema], &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"], LIMIT)?;
    let fail = |s: &str| format!("RuntimeError('claude 실패: {}')", tail(s));
    let j = js::parse(&out).map_err(|_| fail(if out.is_empty() { &err } else { &out }))?;
    if j.get("is_error").is_some_and(J::truthy) || j.get("subtype").and_then(J::s) != Some("success") { return Err(fail(&j.get("result").map_or("None".into(), |r| r.s().map_or_else(|| r.dumps(), String::from)))) }
    let used = |k: &str| j.get("usage").and_then(|u| u.get("server_tool_use")).and_then(|t| t.get(k)).and_then(J::n).unwrap_or(0.0);      // without tool use this field may be missing (switched off with --tools "")
    let web = used("web_search_requests") + used("web_fetch_requests") > 0.0;      // fitting the answer's shape alone takes several turns, so the number of turns is set again by whether a server tool was used
    let response = j.some("structured_output").map_or_else(|| j.get("result").and_then(J::s).unwrap_or("").to_string(), J::ascii);
    let mut raw: Vec<_> = ["num_turns", "usage", "total_cost_usd"].map(|k| (k.to_string(), j.get(k).cloned().unwrap_or(J::Null))).into();
    raw.extend(j.some("modelUsage").map(|m| ("modelUsage".to_string(), m.clone())));      // the model that really answered — llm is the name asked for
    Ok(obj! {"status" => "SUCCESS", "response" => response, "num_turns" => if web { 2i64 } else { 1 }, "llm" => model, "raw" => J::Obj(raw)})
}
pub fn run(bin: &str, prompt: &str, model: &str, schema: &J) -> Res<J> {
    let schema = schema.ascii();
    let first = claude(bin, prompt, model, &schema).and_then(|o| if o.get("response").and_then(J::s).is_some_and(|r| !super::collect::strip(r).is_empty()) { Ok(o) } else { Err("RuntimeError('빈 응답')".into()) });
    first.or_else(|e| Ok(claude(bin, prompt, SONNET, &schema)?.with("fallback_from", format!("{model}: {}", super::collect::cut(&e, 200)))))
}
