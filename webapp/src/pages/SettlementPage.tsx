// The settlement is one English file that at-ops settle writes (reports/settlement.html). It is shown in a frame, and its texts go through the language pack here.
import { useEffect, useRef, useState } from 'react';
import { srv, t } from '../i18n';

/** A text node in the chosen language; the space around it stays. */
export const said = (s: string) => { const x = s.trim(); return x && s.replace(x, () => srv(x)); };

/** `was` keeps the English: this runs again when the strategy names arrive, and a translation is not translated again. */
function speak(doc: Document, was: Map<Node, string>) {
  const put = (n: Node) => { const en = was.get(n) ?? n.nodeValue ?? ''; was.set(n, en); n.nodeValue = said(en); };
  const w = doc.createTreeWalker(doc.body, NodeFilter.SHOW_TEXT);
  while (w.nextNode()) put(w.currentNode);
  for (const k of ['title', 'aria-label', 'alt']) doc.querySelectorAll(`[${k}]`).forEach((e) => put(e.getAttributeNode(k)!));
}

export default function SettlementPage() {
  const [doc, setDoc] = useState<Document | null>(null), was = useRef(new Map<Node, string>());
  useEffect(() => { if (doc?.body) speak(doc, was.current); });
  return <iframe className="settled" title={t('Settlement')} src="/settlement" onLoad={(e) => { was.current = new Map(); setDoc(e.currentTarget.contentDocument); }} />;
}
