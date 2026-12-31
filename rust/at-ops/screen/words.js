// Texts of the screen. Left out: what is shown as it was written (translate="no": reasons and briefing of the model, headlines) and the chart library's own credit line.
(async () => {
  const nap = ms => new Promise(r => setTimeout(r, ms));
  for (let i = 0; i < 2; i++) {      // what is folded has texts too (a section that opened may hold another one)
    document.querySelectorAll('details:not([open])').forEach(e => { e.open = true; });
    document.querySelectorAll('[aria-expanded="false"]:not(.q)').forEach(e => e.click());
    await nap(3000);
  }
  const out = new Set(), D = document.querySelector('iframe')?.contentDocument;
  for (const d of [document, D]) {
    if (!d?.body) continue;
    const w = d.createTreeWalker(d.body, NodeFilter.SHOW_TEXT);
    while (w.nextNode()) { const e = w.currentNode.parentElement, s = w.currentNode.data.trim(); if (s && e && !e.closest('script, style, [translate=no]')) out.add(s); }
    for (const a of ['title', 'placeholder', 'aria-label']) d.querySelectorAll(`[${a}]`).forEach(e => { const s = e.getAttribute(a).trim(); if (s) out.add(s); });
  }
  return [...out].filter(s => s !== 'Charting by TradingView');
})()
