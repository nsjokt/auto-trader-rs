// /api/v2/ops response (rust/at-web) — the server decides, the screen only groups.
export type Level = 'red' | 'yellow' | 'green' | 'gray';
export interface OpsItem { key: string; section: string; label: string; level: Level; detail: string; at: string | null }
export interface Ops {
  generated_at: string; counts: Record<Level, number>; items: OpsItem[]; errors_24h: string[];
  kimp: Record<string, unknown> | null;
}

/** Groups in the server's order (red→yellow→green→gray). engines = engine names for the engine table (in engine:* item order). */
export function groupForView(items: OpsItem[]) {
  return {
    problems: items.filter(i => i.level === 'red' || i.level === 'yellow'),
    ok: items.filter(i => i.level === 'green'),
    gray: items.filter(i => i.level === 'gray'),
    engines: items.filter(i => i.key.startsWith('engine:')).map(i => i.key.slice(7)),
  };
}
