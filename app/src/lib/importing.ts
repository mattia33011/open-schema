// Pure helpers for importing DDL from other dialects (SPEC §3.5); the conversion itself is in the core.
import type { Conversion, ConvertedStatement, Level, Resolution, SourceDialect, Table } from '../api/bindings';
import { nodeSize, tkey, type Pos } from './model';
import { tr } from './lang';

/** Same grid as the core's planner (crates/core/src/import/plan.rs), so ghosts land where tables will. */
export const GRID = { cols: 4, stepX: 300, stepY: 240 };

/** Text worth converting when pasted on the canvas. */
export const looksLikeDdl = (text: string) => /\b(create\s+(table|index|unique\s+index|view)|alter\s+table)\b/i.test(text);

export function counts(statements: ConvertedStatement[]): Record<Level, number> {
  const c: Record<Level, number> = { info: 0, warning: 0, lost: 0 };
  statements.forEach((s) => { c[s.level] += 1; });
  return c;
}

/** Imported tables whose name is already in the Project. */
export const conflicts = (imported: Table[], existing: Table[]) => {
  const have = new Set(existing.map(tkey));
  return imported.map(tkey).filter((k) => have.has(k));
};

/** Alternative ids are `<statement>:<alternative>`. */
export const altId = (statement: number, alt: number) => `${statement}:${alt}`;

/** The Postgres text to import: every converted statement plus the accepted alternatives. */
export function acceptedSql(statements: ConvertedStatement[], accepted: Set<string>): string {
  const parts: string[] = [];
  statements.forEach((s, i) => {
    if (s.postgres) parts.push(s.postgres);
    s.alternatives.forEach((a, j) => { if (accepted.has(altId(i, j))) parts.push(a.sql); });
  });
  return parts.join('\n\n');
}

/** Where the new tables appear, in import order: as the core will place them. */
export function ghostLayout(tables: Table[], at: Pos, skip: Set<string>): Map<string, Pos> {
  const out = new Map<string, Pos>();
  tables.filter((t) => !skip.has(tkey(t))).forEach((t, i) => {
    out.set(tkey(t), { x: at.x + (i % GRID.cols) * GRID.stepX, y: at.y + Math.floor(i / GRID.cols) * GRID.stepY });
  });
  return out;
}

/** A free spot to the right of everything on the diagram. */
export function freeSpot(layout: Map<string, Pos>, tables: Table[]): Pos {
  if (layout.size === 0) return { x: 0, y: 0 };
  const byKey = new Map(tables.map((t) => [tkey(t), t]));
  let right = -Infinity, top = Infinity;
  layout.forEach((p, k) => {
    const t = byKey.get(k);
    right = Math.max(right, p.x + (t ? nodeSize(t).w : 0));
    top = Math.min(top, p.y);
  });
  return { x: Math.round(right + 120), y: Math.round(top) };
}

/** Worst level for each source line (1-based), for the gutter of the side-by-side view. */
export function lineLevels(statements: ConvertedStatement[]): Map<number, Level> {
  const rank: Record<Level, number> = { info: 0, warning: 1, lost: 2 };
  const out = new Map<number, Level>();
  for (const s of statements) {
    for (let l = s.line; l <= s.end_line; l++) {
      const cur = out.get(l);
      if (!cur || rank[s.level] > rank[cur]) out.set(l, s.level);
    }
  }
  return out;
}

/** Resolutions to send, with the default (rename) filled in for every conflict. */
export const resolutionsFor = (keys: string[], chosen: Record<string, Resolution>): Record<string, Resolution> =>
  Object.fromEntries(keys.map((k) => [k, chosen[k] ?? 'rename']));

export const DIALECTS: { id: SourceDialect; label: string }[] = [
  { id: 'mysql', label: 'MySQL' }, { id: 'mariadb', label: 'MariaDB' }, { id: 'mssql', label: 'SQL Server' }, { id: 'sqlite', label: 'SQLite' },
];


export const LEVEL_COLOR = { info: 'var(--green)', warning: 'var(--yellow)', lost: 'var(--red)' } as const;

/** Accepted alternatives are `<statement>:<alternative>` ids: they stay valid only while a new
 * conversion has the same statements in the same places. */
export const sameStatements = (a: Conversion, b: Conversion | undefined) =>
  !!b && a.statements.length === b.statements.length && a.statements.every((s, i) => s.line === b.statements[i].line && s.alternatives.length === b.statements[i].alternatives.length);

/** After a clone with no Project: each chosen `.dbs` becomes a Project in `<root>/open-schema/<file name>` (a Project is one database model); equal names get `-2`, `-3`. */
export function dbsProjects(root: string, files: string[]): { file: string; dir: string }[] {
  const sep = root.includes('\\') ? '\\' : '/', used = new Map<string, number>();
  return files.map((file) => {
    const stem = (file.split(/[\\/]/).pop() ?? file).replace(/\.dbs$/i, '').replace(/[^\w.-]+/g, '_') || tr('modello', 'model');
    const n = (used.get(stem) ?? 0) + 1;
    used.set(stem, n);
    return { file, dir: [root.replace(/[\\/]+$/, ''), 'open-schema', n > 1 ? `${stem}-${n}` : stem].join(sep) };
  });
}
