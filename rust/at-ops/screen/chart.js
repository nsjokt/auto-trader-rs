// Stands between the chart page and the server while it is checked: drawings and price alerts are kept in this tab only, every other write is refused, and a read can be made to fail or to come late.
(() => {
  const K = 'at.check', f0 = window.fetch;
  const mem = () => JSON.parse(sessionStorage.getItem(K) ?? '{"draw":{},"alerts":[],"fail":{},"refused":[]}');      // outlives a reload
  const set = f => { const m = mem(); f(m); sessionStorage.setItem(K, JSON.stringify(m)); };
  const say = (o, status = 200) => new Response(JSON.stringify(o), { status, headers: { 'content-type': 'application/json' } });
  const C = window.__check = { mem, set, hist: [], get refused() { return mem().refused; }, slow: 0 };
  window.fetch = async (u, o = {}) => {
    const url = new URL(String(u?.url ?? u), location.href), p = url.pathname, q = url.searchParams, how = (o.method ?? u?.method ?? 'GET').toUpperCase(), m = mem();
    const why = Object.entries(m.fail).find(([k]) => new RegExp(k).test(`${how} ${p}`))?.[1];
    if (why) return say({ error: why }, 503);
    if (p === '/api/tv/drawings') {
      if (how === 'GET') return say(m.draw[q.get('key')] ?? {});
      const d = JSON.parse(o.body);
      set(m => { m.draw[d.key] = { drawings: d.drawings, layers: d.layers }; });
      return say({ ok: true });
    }
    if (p.startsWith('/api/price_alert')) {
      if (how === 'GET') return say({ alerts: m.alerts });
      if (how === 'POST') set(m => m.alerts.push({ id: String(Date.now()), price: +q.get('price'), dir: q.get('dir'), coin: q.get('coin'), triggered: false }));
      else set(m => { m.alerts = m.alerts.filter(a => a.id !== p.split('/').pop()); });
      return say({ ok: true });
    }
    if (how !== 'GET' && p !== '/api/indicators/compute') { set(m => m.refused.push(`${how} ${p}`)); return say({ error: 'refused: the screen check writes nothing' }, 403); }
    if (p.endsWith('/history')) { C.hist.push(url.href); if (C.slow) await new Promise(r => setTimeout(r, C.slow)); }
    return f0(u, o);
  };
})();
