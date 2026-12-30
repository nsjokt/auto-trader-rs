import { afterEach, expect, it, vi } from 'vitest';
import page from '../../../rust/at-ops/src/settle/page.html?raw';
import render from '../../../rust/at-ops/src/settle/render.rs?raw';
import { setLang } from '../i18n';
import { said } from './SettlementPage';

vi.stubGlobal('document', { documentElement: { lang: '' } });
afterEach(() => setLang('en'));

it('says every text of the settlement page in Korean, and leaves the space and the numbers', () => {
  const texts = [...page.replace(/<style>[^]*?<\/style>/, '').matchAll(/>([^<]+)<|aria-label="([^"]+)"/g)].map((m) => (m[1] ?? m[2]).trim().replace(/&amp;/g, '&')).filter((s) => /[a-z]{2}/i.test(s.replace(/@\w+@/g, '')));
  expect(texts.length).toBeGreaterThan(50);
  setLang('ko');
  expect(texts.map((s) => s.replace(/@\w+@/g, '1')).filter((s) => !/^(PF|Sharpe)$/.test(s) && !/[가-힣]/.test(said(s)))).toEqual([]);
  // made-up values: the public copy holds no results
  expect(said('\n total X1% · per year X2% ')).toBe('\n 누적 X1% · 연환산 X2% ');
  expect(said('holding Bitcoin 1 : SPY 9 over the same span X1% a year (drawdown X2%) · deposit X3% a year')).toBe('같은 기간 비트코인 1 : SPY 9 보유 연 X1%(낙폭 X2%) · 예금 연 X3%');
  expect(said('Bitcoin total X1% · max drawdown X2%')).toBe('비트코인 누적 X1% · 최대 낙폭 X2%');
  expect(said('bottom 2001-02-03 · longest recovery 4 days')).toBe('바닥 2001-02-03 · 회복까지 최장 4일');
  expect(said('positive months 1/2 · worst month −$3 (2001-02)')).toBe('양수인 달 1/2 · 최악 월 −$3 (2001-02)');
  expect(said('start $1 · 2001-02-03 ~ 2001-02-04')).toBe('시작 $1 · 2001-02-03 ~ 2001-02-04');
  expect(render).toContain('trades CSV');
  expect([said('trades CSV'), said('chart'), said(' \n ')]).toEqual(['거래 CSV', '차트', '']);
});
