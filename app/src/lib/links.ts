// Foreign keys drawn on the canvas and their Cardinality (SPEC §3.2). Pure helpers, covered by unit tests.
import type { ForeignKey, Op, ProjectView, Table } from '../api/bindings';
import { column, freeName, pkColumns, qkey, refColumns, tkey } from './model';
import { tr } from './lang';

export type Cardinality = '1:1' | 'N:1';
export type LinkKind = 'N:1' | '1:1' | '1:N';

/** Column sets declared unique by the table itself (PRIMARY KEY, UNIQUE). Indexes are not counted. */
const uniqueKeys = (t: Table): string[][] =>
  t.constraints.flatMap((c) => ('PrimaryKey' in c.kind ? [c.kind.PrimaryKey.columns] : 'Unique' in c.kind ? [c.kind.Unique.columns] : []));

const covers = (key: string[], cols: string[]) => key.length > 0 && key.every((k) => cols.includes(k));

/** 1:1 when the FK columns already contain a key of the child table, otherwise N:1. */
export const cardinality = (child: Table, fk: ForeignKey): Cardinality =>
  uniqueKeys(child).some((k) => covers(k, fk.columns)) ? '1:1' : 'N:1';

/** True when the child may have no parent: some FK column accepts NULL. */
export const optional = (child: Table, fk: ForeignKey) =>
  fk.columns.some((c) => !child.columns.find((x) => x.name === c)?.not_null);

/** Why the cardinality of this FK cannot be changed from the Inspector, if it cannot. */
export function cardinalityLock(child: Table, fk: ForeignKey): string | undefined {
  if (covers(pkColumns(child), fk.columns)) return tr('Le colonne della chiave esterna fanno parte della chiave primaria: la relazione è per forza 1:1.', 'The foreign key\'s columns are part of the primary key: the relationship can only be 1:1.');
  return undefined;
}

const names = (t: Table) => [...t.foreign_keys.map((f) => f.name), ...t.constraints.map((c) => c.name), ...t.indexes.map((i) => i.name)];

/** Ops that make the FK 1:1 (add a UNIQUE on its columns) or N:1 (drop the UNIQUE ones that make it 1:1). */
export function cardinalityOps(tables: Table[], child: Table, fk: ForeignKey, want: Cardinality): { ops: Op[] } | { error: string } {
  if (cardinality(child, fk) === want) return { ops: [] };
  const lock = cardinalityLock(child, fk);
  if (lock) return { error: lock };
  if (want === '1:1') {
    const name = freeName(`${child.name.name}_${fk.columns.join('_')}_key`, names(child));
    return { ops: [{ kind: 'Model', op: 'AddConstraint', table: child.name, constraint: { name, kind: { Unique: { columns: fk.columns, nulls_not_distinct: false } }, annotations: [] } }] };
  }
  const drop = child.constraints.flatMap((c) => ('Unique' in c.kind && covers(c.kind.Unique.columns, fk.columns) ? [{ name: c.name, cols: c.kind.Unique.columns }] : []));
  for (const c of drop) {
    const cols = c.cols;
    const user = tables.flatMap((t) => t.foreign_keys.filter((f) => qkey(f.ref_table) === tkey(child) && sameSet(refColumns(f.ref_columns, child), cols)).map((f) => `${tkey(t)}.${f.name}`));
    if (user.length) return { error: tr(`Il vincolo ${c.name} è usato da ${user.join(', ')}: non si può togliere.`, `The constraint ${c.name} is used by ${user.join(', ')}: it cannot be removed.`) };
  }
  return { ops: drop.map((c) => ({ kind: 'Model', op: 'DropConstraint', table: child.name, name: c.name })) };
}

/** A serial key is referenced by a plain integer column (no sequence, no default). */
const SERIAL = new Map([['serial', 'integer'], ['serial4', 'integer'], ['bigserial', 'bigint'], ['serial8', 'bigint'], ['smallserial', 'smallint'], ['serial2', 'smallint']]);
const plainType = (t: string) => SERIAL.get(t.toLowerCase()) ?? t;

const sameSet = (a: string[], b: string[]) => a.length === b.length && a.every((x) => b.includes(x));

/**
 * A FK from dragging column `fromCol` of `from` onto `to` (onto column `toCol`, or onto its header when absent).
 * N:1 and 1:1: the FK is on `from`; 1:N: on `to`. On a header the missing column is the parent's single-column
 * primary key, or a new nullable `<parent>_<column>` in the child.
 */
export function linkOps(view: ProjectView, from: string, fromCol: string, to: string, toCol: string | undefined, kind: LinkKind): { ops: Op[] } | { error: string } {
  const a = view.tables.find((t) => tkey(t) === from), b = view.tables.find((t) => tkey(t) === to);
  if (!a || !b) return { error: tr('Tabella inesistente.', 'The table does not exist.') };
  if (kind === '1:N' && a === b) return { error: tr('Su una tabella collegata a sé stessa 1:N coincide con N:1.', 'On a table linked to itself, 1:N is the same as N:1.') };
  const [child, parent] = kind === '1:N' ? [b, a] : [a, b];
  let childCol = kind === '1:N' ? toCol : fromCol;
  let parentCol = kind === '1:N' ? fromCol : toCol;
  if (parentCol === undefined) {
    const pk = pkColumns(parent);
    if (pk.length !== 1) return { error: tr(`${tkey(parent)} non ha una chiave primaria a colonna singola: trascina colonna su colonna.`, `${tkey(parent)} has no single-column primary key: drag column onto column.`) };
    parentCol = pk[0];
  }
  const unique = sameSet(pkColumns(parent), [parentCol]) || parent.constraints.some((c) => 'Unique' in c.kind && sameSet(c.kind.Unique.columns, [parentCol]));
  if (!unique) return { error: tr(`${tkey(parent)}.${parentCol} non è chiave primaria né UNIQUE: una chiave esterna deve puntare a una colonna unica.`, `${tkey(parent)}.${parentCol} is neither a primary key nor UNIQUE: a foreign key must point to a unique column.`) };
  if (child === parent && childCol === parentCol) return { error: tr('Una colonna non può fare riferimento a sé stessa.', 'A column cannot reference itself.') };
  const ops: Op[] = [];
  const taken = names(child);
  if (childCol === undefined) {
    const type = plainType(parent.columns.find((c) => c.name === parentCol)!.data_type);
    childCol = freeName(`${parent.name.name}_${parentCol}`, child.columns.map((c) => c.name));
    ops.push({ kind: 'Model', op: 'AddColumn', table: child.name, column: column(childCol, type), position: null });
  } else {
    const existing = child.foreign_keys.find((f) => f.columns.length === 1 && f.columns[0] === childCol && qkey(f.ref_table) === tkey(parent));
    // Already linked: 1:1 on an N:1 link only adds the UNIQUE (as the arc menu does).
    if (existing && kind === '1:1' && cardinality(child, existing) === 'N:1') return cardinalityOps([child, parent], child, existing, '1:1');
    if (existing) return { error: tr(`${tkey(child)}.${childCol} punta già a ${tkey(parent)}.`, `${tkey(child)}.${childCol} already points to ${tkey(parent)}.`) };
  }
  const name = freeName(`${child.name.name}_${childCol}_fkey`, taken);
  taken.push(name);
  ops.push({
    kind: 'Model', op: 'AddForeignKey', table: child.name,
    foreign_key: { name, columns: [childCol], ref_table: parent.name, ref_columns: [parentCol], on_delete: 'NoAction', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] },
  });
  if (kind === '1:1' && !uniqueKeys(child).some((k) => covers(k, [childCol!]))) {
    ops.push({ kind: 'Model', op: 'AddConstraint', table: child.name, constraint: { name: freeName(`${child.name.name}_${childCol}_key`, taken), kind: { Unique: { columns: [childCol], nulls_not_distinct: false } }, annotations: [] } });
  }
  return { ops };
}
