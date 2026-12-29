//! 모델 부르기 — claude 구독의 Opus 먼저(12-26 사용자 지시 'llm 판단은 오푸스'·'오푸스 5.6', 그 전은 Gemini), 실패·한도면 같은 구독의 Sonnet. 어느 모델이 판단했는지는 답의 llm 에 남긴다.
use super::js::{self, J};
use crate::brief::{cli, tail};
use crate::{obj, Res};
use std::time::Duration;

const SONNET: &str = "claude-sonnet-5-5";
const LIMIT: Duration = Duration::from_secs(960);      // 15분을 넘긴 판단은 어차피 무효

pub fn claude(bin: &str, prompt: &str, model: &str, schema: &str) -> Res<J> {
    let (out, err) = cli(bin, &["-p", prompt, "--model", model, "--output-format", "json", "--tools", "", "--no-session-persistence", "--setting-sources", "", "--json-schema", schema], &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"], LIMIT)?;
    let fail = |s: &str| format!("RuntimeError('claude 실패: {}')", tail(s));
    let j = js::parse(&out).map_err(|_| fail(if out.is_empty() { &err } else { &out }))?;
    if j.get("is_error").is_some_and(J::truthy) || j.get("subtype").and_then(J::s) != Some("success") { return Err(fail(&j.get("result").map_or("None".into(), |r| r.s().map_or_else(|| r.dumps(), String::from)))) }
    let used = |k: &str| j.get("usage").and_then(|u| u.get("server_tool_use")).and_then(|t| t.get(k)).and_then(J::n).unwrap_or(0.0);      // 도구를 안 쓰면 이 칸이 없을 수 있다(--tools "" 로 껐다)
    let web = used("web_search_requests") + used("web_fetch_requests") > 0.0;      // 답 모양 맞추기만으로도 여러 턴이라, 턴 수는 서버 도구를 썼는지로 다시 매긴다
    let response = j.some("structured_output").map_or_else(|| j.get("result").and_then(J::s).unwrap_or("").to_string(), J::ascii);
    let mut raw: Vec<_> = ["num_turns", "usage", "total_cost_usd"].map(|k| (k.to_string(), j.get(k).cloned().unwrap_or(J::Null))).into();
    raw.extend(j.some("modelUsage").map(|m| ("modelUsage".to_string(), m.clone())));      // 실제로 답한 모델 — llm 은 부탁한 이름이다
    Ok(obj! {"status" => "SUCCESS", "response" => response, "num_turns" => if web { 2i64 } else { 1 }, "llm" => model, "raw" => J::Obj(raw)})
}
pub fn run(bin: &str, prompt: &str, model: &str, schema: &J) -> Res<J> {
    let schema = schema.ascii();
    let first = claude(bin, prompt, model, &schema).and_then(|o| if o.get("response").and_then(J::s).is_some_and(|r| !super::collect::strip(r).is_empty()) { Ok(o) } else { Err("RuntimeError('빈 응답')".into()) });
    first.or_else(|e| Ok(claude(bin, prompt, SONNET, &schema)?.with("fallback_from", format!("{model}: {}", super::collect::cut(&e, 200)))))
}
