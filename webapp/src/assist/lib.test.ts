// @ts-nocheck — node-only test (fs·path); the webapp tsconfig has no node types
// whether the system prompt file the server uses (dashboard/openui_prompt.txt) matches this library — if not, `UPDATE_OPENUI_PROMPT=1 npx vitest run src/assist`.
import { readFileSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { assistPrompt, parseAssist, PICK } from './lib';

const FILE = resolve(__dirname, '../../../dashboard/openui_prompt.txt');

describe('assist OpenUI library', () => {
  it('server prompt file matches the library', () => {
    const p = assistPrompt();
    if (process.env.UPDATE_OPENUI_PROMPT) writeFileSync(FILE, p);
    expect(readFileSync(FILE, 'utf8')).toBe(p);
    expect(p.length).toBeLessThan(8000);
  });
  it('only picked components parse; markdown is rejected', () => {
    const ok = parseAssist('root = Stack([t])\nt = TextContent("hi")');
    expect(ok.meta.errors.length).toBe(0);
    const bad = parseAssist('root = Stack([m])\nm = MarkDownRenderer("**x**")');
    expect(bad.meta.errors.length + bad.meta.unresolved.length).toBeGreaterThan(0);
    expect(PICK).not.toContain('MarkDownRenderer');
  });
});
