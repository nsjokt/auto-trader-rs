// 화면이 받은 관제판 응답을 종목·시각과 함께 적어 둔다(화면 값과 견주려고) — fetch 를 감싼다
window.__seen = {};
const f0 = window.fetch;
window.fetch = async (...a) => {
  const r = await f0(...a);
  try {
    const m = String(a[0]?.url ?? a[0]).match(/\/api\/v2\/board\/([a-z]+)(\?.*)?$/);
    if (m && r.ok) r.clone().json().then(d => (window.__seen[m[1]] ??= []).push(
      m[1] === 'book' ? [d.coin, d.bids[0]?.[0], d.asks[0]?.[0], d.bids[0]?.[1], d.asks[0]?.[1]] : m[1] === 'tape' ? [d.coin, d.trades.at(-1)?.[0]] : m[1] === 'candles' ? [d.coin, d.tf, d.candles.length] : [m[2] ?? '']))
      .catch(e => (window.__spyErrors ??= []).push(String(e)));
  } catch (e) { (window.__spyErrors ??= []).push(String(e)); }
  return r;
};
