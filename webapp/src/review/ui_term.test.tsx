// The ? next to a word: a labelled button that opens an explanation in place, closes on a second press or Esc
import { expect, it, vi } from 'vitest';
const H = vi.hoisted(() => ({ i: 0, cells: [] as any[], focused: false }));
vi.mock('react', async orig => {
  const R = await orig<any>();
  const useState = (v: any) => { const k = H.i++; if (!(k in H.cells)) H.cells[k] = typeof v === 'function' ? v() : v;
    return [H.cells[k], (x: any) => { H.cells[k] = typeof x === 'function' ? x(H.cells[k]) : x; }]; };
  const useRef = () => { const k = H.i++; if (!(k in H.cells)) H.cells[k] = { current: { focus: () => { H.focused = true; } } }; return H.cells[k]; };
  return { ...R, default: R, useState, useRef };
});
import Term, { GLOSSARY } from '../components/Term';
const draw = () => { H.i = 0; return Term({ k: 'paper', children: 'Paper trading' }) as any; };
const kids = (n: any): any[] => (n == null || typeof n !== 'object' ? [] : Array.isArray(n) ? n.flatMap(kids) : [n, ...kids(n.props?.children)]);
const button = (n: any) => kids(n).find(x => x.type === 'button');
const box = (n: any) => kids(n).find(x => x.props?.className === 'tbox');
const ev = (key = '') => ({ key, stopPropagation() {} });
it('a real button with a label and aria-expanded; press opens, second press closes, Esc closes and gives focus back', () => {
  let n = draw();
  expect(button(n).props).toMatchObject({ type: 'button', 'aria-expanded': false, 'aria-label': 'What does this mean?' });
  expect(box(n)).toBeUndefined();
  button(n).props.onClick(ev()); n = draw();
  expect(button(n).props['aria-expanded']).toBe(true); expect(box(n).props.children).toBe(GLOSSARY.paper); expect(box(n).props.role).toBe('note');
  button(n).props.onClick(ev()); n = draw();
  expect(box(n)).toBeUndefined();
  button(n).props.onClick(ev()); n = draw();
  n.props.onKeyDown(ev('Enter')); n = draw(); expect(box(n)).toBeDefined();      // only Esc closes
  n.props.onKeyDown(ev('Escape')); n = draw();
  expect(box(n)).toBeUndefined(); expect(H.focused).toBe(true);
});
