// Pure helpers for the Documentazione view (SPEC §3.4).
import type { Table } from '../api/bindings';
import { qkey, tkey } from './model';

export type Coverage = { tables: [number, number]; columns: [number, number] };

/** Documented / total tables and columns (a comment that is only spaces does not count). */
export function coverage(tables: Table[]): Coverage {
  const has = (c: string | null) => !!c?.trim();
  const cols = tables.flatMap((t) => t.columns);
  return { tables: [tables.filter((t) => has(t.comment)).length, tables.length], columns: [cols.filter((c) => has(c.comment)).length, cols.length] };
}

export const percent = ([done, total]: [number, number]) => (total ? Math.round((done / total) * 100) : 100);

/** A table lacks documentation when it or one of its columns has no comment. */
export const undocumented = (t: Table) => !t.comment?.trim() || t.columns.some((c) => !c.comment?.trim());

/** Index entries: matching the query on table or column names, optionally only undocumented ones. */
export function docIndex(tables: Table[], q: string, onlyUndocumented: boolean): Table[] {
  const s = q.trim().toLowerCase();
  return tables.filter((t) => (!onlyUndocumented || undocumented(t)) && (!s || tkey(t).toLowerCase().includes(s) || t.columns.some((c) => c.name.toLowerCase().includes(s))));
}

export type Relation = { dir: 'out' | 'in'; table: string; columns: string[]; refColumns: string[]; name: string; onDelete: string };

/** Foreign keys from this table (out) and towards it (in). */
export function relations(tables: Table[], key: string): Relation[] {
  const t = tables.find((x) => tkey(x) === key);
  const out: Relation[] = (t?.foreign_keys ?? []).map((f) => ({ dir: 'out', table: qkey(f.ref_table), columns: f.columns, refColumns: f.ref_columns, name: f.name, onDelete: f.on_delete }));
  const inc: Relation[] = tables.flatMap((x) => x.foreign_keys.filter((f) => qkey(f.ref_table) === key).map((f) => ({ dir: 'in' as const, table: tkey(x), columns: f.columns, refColumns: f.ref_columns, name: f.name, onDelete: f.on_delete })));
  return [...out, ...inc];
}

/** Tables linked to this one by a foreign key, either way, without repeats. */
export const linked = (tables: Table[], key: string) => [...new Set(relations(tables, key).map((r) => r.table).filter((k) => k !== key))];
