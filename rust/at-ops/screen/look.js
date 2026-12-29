(() => {
  const t = s => document.querySelector(s)?.textContent ?? null, h = s => { let x = 5381; for (const c of s) x = ((x << 5) + x + c.charCodeAt(0)) | 0; return x; };
  return { rows: h([...document.querySelectorAll('[data-panel=book] .ob')].map(e => e.textContent).join('|')), px: t('[data-panel=candles] .pickrow b'), coin: document.querySelector('[data-panel=candles] select')?.value ?? null,
    bookTitle: t('[data-panel=book] h2 span'), bookNote: t('[data-panel=book] .note'), tapeTitle: t('[data-panel=tape] h2 span'),
    tf: t('[data-panel=candles] .seg button.on'), wait: !!document.querySelector('[data-panel=candles].wait, [data-panel=book].wait, [data-panel=tape].wait'),
    canvas: h([...document.querySelectorAll('[data-panel=candles] canvas')].map(c => c.toDataURL()).join('')), tiles: document.querySelectorAll('.board .heat > div').length,
    cards: document.querySelectorAll('.board .grid > section').length, nTape: (window.__seen.tape ?? []).length, vis: document.visibilityState,
    book: window.__seen.book ?? [], candles: (window.__seen.candles ?? []).at(-1) ?? null, spyErrors: window.__spyErrors ?? [] };
})()
