import { describe, expect, it } from 'vitest';
import { groupForView, type OpsItem } from './ops';

const it_ = (key: string, level: OpsItem['level'], section = 'Jobs'): OpsItem =>
  ({ key, section, label: key, level, detail: '', at: null });

describe('ops', () => {
  it('problems first in server order, ok/gray folded', () => {
    const g = groupForView([it_('a', 'red'), it_('b', 'yellow'), it_('c', 'green'), it_('d', 'gray')]);
    expect(g.problems.map(i => i.key)).toEqual(['a', 'b']);
    expect(g.ok.map(i => i.key)).toEqual(['c']);
    expect(g.gray.map(i => i.key)).toEqual(['d']);
  });
  it('engine rows are not in the problem list twice', () => {
    const g = groupForView([it_('engine:x', 'yellow', 'Engine'), it_('parity:x', 'red', 'Parity')]);
    expect(g.problems.map(i => i.key)).toEqual(['engine:x', 'parity:x']);
    expect(g.engines).toEqual(['x']);
  });
});
