// 12-25: no economic release was received and the 'Calendar' cell said nothing (the January jobs release was missing from the list and looked like no event)
import { Calendar } from '../board/panels';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { expect, it } from 'vitest';
import { renderToStaticMarkup } from 'react-dom/server';

const html = (macro: boolean, events: object[], macro_error?: string) => {
  const qc = new QueryClient({ defaultOptions: { queries: { enabled: false } } });
  qc.setQueryData(['board', 'calendar'], { events, days: 14, macro, macro_error });
  return renderToStaticMarkup(<QueryClientProvider client={qc}><Calendar /></QueryClientProvider>);
};
it.each([[[]], [[{ date: '2027-01-01', title: 'US market holiday', importance: null }]]])('when economic releases are missing from the list it says so', ev => {
  expect(html(false, ev)).toContain('have no dates at the source (FRED) yet');
  expect(html(true, ev)).not.toContain('no dates at the source');
});
it('does not mix up what was not received with what does not exist yet', () => {
  const h = html(false, [], 'timed out');
  expect(h).toContain('unreadable — timed out'); expect(h).not.toContain('no dates at the source');
  expect(html(false, [])).not.toContain('unreadable');
});
