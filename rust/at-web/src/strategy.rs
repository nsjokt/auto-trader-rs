//! 전략 표 — 화면에 놓는 차례·이름·차트 모양. 종목은 설정(config.yaml)에서, 돌고 있는지는 봇이 쓴 배치 목록에서.
use at_runtime::data::Res;
use serde_json::Value;
use std::sync::LazyLock;

pub struct Plan { pub id: &'static str, pub label: &'static str, pub preset: &'static str, pub interval: &'static str, pub venue: &'static str, pub coins: &'static [&'static str] }
/// 엔진 이름의 앞부분 = id. 종목이 빈 것 = 최근 거래한 종목. Built from the engine registration table (strategies with a screen plan, in engine order).
pub static PLANS: LazyLock<Vec<Plan>> = LazyLock::new(|| {
    at_engines::registry::strategies().iter().filter_map(|s| s.screen.as_ref().map(|c| Plan { id: s.decl.id, label: s.decl.label, preset: c.preset, interval: c.interval, venue: c.venue, coins: c.coins })).collect()
});

/// The longest id wins (an id can be the start of another).
pub fn of(engine: &str) -> Option<&'static Plan> { PLANS.iter().filter(|p| engine.starts_with(p.id)).max_by_key(|p| p.id.len()) }
impl Plan {
    /// 두 시장의 가격 차를 사는 전략 — 한쪽 가격으로 손익을 재지 않는다.
    pub fn hedge(&self) -> bool { self.venue.is_empty() }
    /// 정해 둔 종목이 없는 전략은 빈 목록.
    pub fn coins(&self, cfg: &Value) -> Res<Vec<String>> { if self.coins.is_empty() { Ok(vec![]) } else { list(cfg, self.coins) } }
}
/// 설정의 종목 목록, 대문자. 설정에 그 전략이 아예 없으면 빈 목록, 있는데 목록을 못 읽으면 오류.
pub fn list(cfg: &Value, path: &[&str]) -> Res<Vec<String>> {
    if path[..path.len() - 1].iter().fold(cfg, |v, k| &v[k]).is_null() { return Ok(vec![]) }
    path.iter().fold(cfg, |v, k| &v[k]).as_array().and_then(|l| l.iter().map(|c| c.as_str().map(str::to_uppercase)).collect()).ok_or_else(|| format!("{} of config.yaml is not a list of symbols", path.join(".")))
}

fn is_tf(t: &str) -> bool { t.len() > 1 && t.ends_with(['m', 'h', 'd']) && t[..t.len() - 1].bytes().all(|b| b.is_ascii_digit()) }
/// 엔진 이름에 적힌 봉 주기.
pub fn tf(engine: &str) -> &str { engine.split('_').find(|t| is_tf(t)).unwrap_or("1d") }
/// 엔진 이름에 적힌 거래소. 두 거래소를 쓰는 전략은 선물 쪽.
pub fn venue(engine: &str) -> &str { engine.split('_').find_map(|t| match t { "upbit-binance" => Some("binance"), "okx" | "bybit" | "binance" | "upbit" => Some(t), _ => None }).unwrap_or("binance") }
