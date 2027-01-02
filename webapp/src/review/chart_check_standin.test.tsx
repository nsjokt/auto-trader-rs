// The stand-in between the chart page and the server while `at-ops screen` works the page (rust/at-ops/screen/chart.js): nothing may reach the operating ledger, and nothing it refused may be forgotten.
import { expect, it } from 'vitest';
import standIn from '../../../rust/at-ops/screen/chart.js?raw';
/** One tab: every load() is a new document of it — sessionStorage stays, window is new. */
function tab() {
  const kept = new Map<string, string>(), sent: string[] = [];
  const store = { getItem: (k: string) => kept.get(k) ?? null, setItem: (k: string, v: string) => { kept.set(k, v); } };
  const load = () => {
    const w: any = { fetch: async (u: any, o: any = {}) => { sent.push(`${(o.method ?? u?.method ?? 'GET').toUpperCase()} ${new URL(String(u?.url ?? u), 'http://op').pathname}`); return new Response('{}'); } };
    new Function('window', 'sessionStorage', 'location', standIn)(w, store, { href: 'http://op/app/chart' });
    return w;
  };
  return { load, sent };
}
const ORDER = '/api/v2/board/manual/order';
it('a write the page tried before a reload is still known at the end of the run', async () => {
  const t = tab();
  const r = await t.load().fetch(ORDER, { method: 'POST', body: '{}' });
  expect([r.status, t.sent]).toEqual([403, []]);
  expect(t.load().__check.refused).toEqual([`POST ${ORDER}`]);
});
it('a write sent as a Request object does not reach the server; a read does', async () => {
  const t = tab(), w = t.load();
  await w.fetch(new Request(`http://op${ORDER}`, { method: 'POST', body: '{}' }));
  await w.fetch('/api/status');
  expect(t.sent).toEqual(['GET /api/status']);
});
