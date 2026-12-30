import { describe, expect, it } from 'vitest';
import type { Constraint, ForeignKey, ProjectView, Table } from '../api/bindings';
import { cardinality, cardinalityLock, cardinalityOps, linkOps, optional } from './links';
import { column } from './model';

const pk = (...columns: string[]): Constraint => ({ name: 'pk', kind: { PrimaryKey: { columns } }, annotations: [] });
const uq = (name: string, ...columns: string[]): Constraint => ({ name, kind: { Unique: { columns, nulls_not_distinct: false } }, annotations: [] });
const t = (name: string, extra: Partial<Table> = {}): Table => ({
  name: { schema: 'public', name }, columns: [column('id', 'bigint', { not_null: true }), column('ref', 'bigint'), column('code', 'varchar(10)', { not_null: true })],
  constraints: [pk('id')], foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [], ...extra,
});
const fk = (columns: string[], to = 'parent', ref_columns: string[] = []): ForeignKey => ({
  name: `fk_${columns.join('_')}`, columns, ref_table: { schema: 'public', name: to }, ref_columns, on_delete: 'NoAction', on_update: 'NoAction',
  match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [],
});
const view = (tables: Table[]): ProjectView => ({ root: '/p', name: 'p', tables, objects: [], diagrams: {}, issues: [], can_undo: false, can_redo: false });

describe('cardinality', () => {
  it('is 1:1 when a PRIMARY KEY or UNIQUE is contained in the FK columns, N:1 otherwise', () => {
    expect(cardinality(t('c'), fk(['ref']))).toBe('N:1');
    expect(cardinality(t('c', { constraints: [pk('id'), uq('u', 'ref')] }), fk(['ref']))).toBe('1:1');
    expect(cardinality(t('c'), fk(['id']))).toBe('1:1');
    expect(cardinality(t('c', { constraints: [uq('u', 'ref', 'code')] }), fk(['ref']))).toBe('N:1'); // wider key: not unique alone
    expect(cardinality(t('c', { constraints: [uq('u', 'ref')] }), fk(['ref', 'code']))).toBe('1:1');
    expect(cardinality(t('c', { constraints: [uq('u')] }), fk(['ref']))).toBe('N:1'); // empty key never counts
    expect(cardinality(t('c', { constraints: [{ name: 'k', kind: { Check: { expr: 'ref > 0' } }, annotations: [] }] }), fk(['ref']))).toBe('N:1');
    // A unique index is not a declared key.
    expect(cardinality(t('c', { constraints: [], indexes: [{ name: 'i', unique: true, columns: ['ref'], definition: '', annotations: [] }] }), fk(['ref']))).toBe('N:1');
  });

  it('is optional when any FK column accepts NULL', () => {
    expect(optional(t('c'), fk(['ref']))).toBe(true);
    expect(optional(t('c'), fk(['code']))).toBe(false);
    expect(optional(t('c'), fk(['code', 'ref']))).toBe(true);
    expect(optional(t('c'), fk(['gone']))).toBe(true);
    // A column of the primary key does not, even when the file does not say NOT NULL.
    expect(optional(t('c', { constraints: [pk('ref')] }), fk(['ref']))).toBe(false);
  });
});

describe('cardinalityOps', () => {
  const parent = t('parent');
  it('adds a UNIQUE for 1:1 with a free name, nothing when already there', () => {
    const c = t('child', { constraints: [pk('id'), uq('child_ref_key', 'code')] });
    expect(cardinalityOps([parent, c], c, fk(['ref']), '1:1')).toEqual({ ops: [{ kind: 'Model', op: 'AddConstraint', table: c.name, constraint: uq('child_ref_key_2', 'ref') }] });
    expect(cardinalityOps([parent, c], c, fk(['ref']), 'N:1')).toEqual({ ops: [] });
  });
  it('drops the UNIQUE constraints that make it 1:1, unless a FK uses them', () => {
    const c = t('child', { constraints: [pk('id'), uq('u1', 'ref'), uq('u2', 'ref', 'code'), uq('u3', 'code')] });
    expect(cardinalityOps([parent, c], c, fk(['ref', 'code']), 'N:1')).toEqual({
      ops: ['u1', 'u2', 'u3'].map((name) => ({ kind: 'Model', op: 'DropConstraint', table: c.name, name })),
    });
    const user = t('user', { foreign_keys: [{ ...fk(['ref'], 'child', ['ref']), name: 'user_ref_fkey' }] });
    expect(cardinalityOps([parent, c, user], c, fk(['ref']), 'N:1')).toEqual({ error: 'Il vincolo u1 è usato da public.user.user_ref_fkey: non si può togliere.' });
    // A FK to another column of the same table does not block.
    const other = t('other', { foreign_keys: [fk(['ref'], 'child', ['code'])] });
    expect('ops' in cardinalityOps([parent, c, other], c, fk(['ref']), 'N:1')).toBe(true);
    // Same columns, other table: does not block either.
    const elsewhere = t('elsewhere', { foreign_keys: [fk(['ref'], 'parent', ['ref'])] });
    expect('ops' in cardinalityOps([parent, c, elsewhere], c, fk(['ref']), 'N:1')).toBe(true);
  });
  it('is locked when the FK columns hold the primary key', () => {
    const c = t('child');
    expect(cardinalityLock(c, fk(['id']))).toContain('chiave primaria');
    expect(cardinalityLock(c, fk(['ref']))).toBeUndefined();
    expect(cardinalityLock(t('c', { constraints: [] }), fk(['ref']))).toBeUndefined();
    expect(cardinalityOps([c], c, fk(['id']), 'N:1')).toEqual({ error: expect.stringContaining('per forza 1:1') });
  });
});

describe('linkOps', () => {
  const parent = t('parent', { constraints: [pk('id'), uq('parent_code_key', 'code')] });
  const child = t('child', { foreign_keys: [{ ...fk(['ref'], 'other'), name: 'child_ref_fkey' }], indexes: [{ name: 'child_ref_fkey_2', unique: false, columns: ['ref'], definition: '', annotations: [] }] });
  const v = view([parent, child]);
  const fkOp = (ops: unknown) => (ops as { ops: { foreign_key?: ForeignKey; op: string }[] }).ops.find((o) => o.op === 'AddForeignKey')!;

  it('N:1 puts the FK on the dragged table, towards a unique column', () => {
    const r = linkOps(v, 'public.child', 'ref', 'public.parent', 'id', 'N:1');
    expect(r).toEqual({ ops: [expect.objectContaining({ op: 'AddForeignKey', table: child.name })] });
    expect(fkOp(r).foreign_key).toMatchObject({ name: 'child_ref_fkey_3', columns: ['ref'], ref_table: parent.name, ref_columns: ['id'] });
    expect(fkOp(linkOps(v, 'public.child', 'code', 'public.parent', 'code', 'N:1')).foreign_key!.ref_columns).toEqual(['code']);
    expect(linkOps(v, 'public.child', 'ref', 'public.parent', 'ref', 'N:1')).toEqual({ error: expect.stringContaining('non è chiave primaria') });
    expect(linkOps(v, 'public.child', 'ref', 'public.nope', 'id', 'N:1')).toEqual({ error: 'Tabella inesistente.' });
    expect(linkOps(v, 'public.nope', 'ref', 'public.parent', 'id', 'N:1')).toEqual({ error: 'Tabella inesistente.' });
    const linked = view([parent, t('c2', { foreign_keys: [fk(['ref'])] })]);
    expect(linkOps(linked, 'public.c2', 'ref', 'public.parent', 'id', 'N:1')).toEqual({ error: 'public.c2.ref punta già a public.parent.' });
    // A composite FK on the same column is not "already linked".
    const composite = view([parent, t('c3', { foreign_keys: [fk(['ref', 'code'])] })]);
    expect('ops' in linkOps(composite, 'public.c3', 'ref', 'public.parent', 'id', 'N:1')).toBe(true);
  });

  it('1:1 also adds a UNIQUE on the FK column, unless one is there', () => {
    const r = linkOps(v, 'public.child', 'ref', 'public.parent', 'id', '1:1') as { ops: unknown[] };
    expect(r.ops).toEqual([
      expect.objectContaining({ op: 'AddForeignKey' }),
      { kind: 'Model', op: 'AddConstraint', table: child.name, constraint: uq('child_ref_key', 'ref') },
    ]);
    const already = t('c4', { constraints: [pk('id'), uq('c4_ref_key', 'ref')] });
    expect((linkOps(view([parent, already]), 'public.c4', 'ref', 'public.parent', 'id', '1:1') as { ops: unknown[] }).ops).toHaveLength(1);
    // FK on the primary key: already 1:1, no UNIQUE added.
    const clash = t('c5', { constraints: [pk('id')] });
    const ops = (linkOps(view([parent, clash]), 'public.c5', 'id', 'public.parent', 'id', '1:1') as { ops: { op: string }[] }).ops;
    expect(ops.map((o) => o.op)).toEqual(['AddForeignKey']); // the PK already makes it 1:1
  });

  it('1:N puts the FK on the drop target, refused on a self-reference', () => {
    const r = linkOps(v, 'public.parent', 'id', 'public.child', 'ref', '1:N');
    expect(fkOp(r).foreign_key).toMatchObject({ columns: ['ref'], ref_table: parent.name, ref_columns: ['id'] });
    expect((r as { ops: { table: unknown }[] }).ops[0].table).toEqual(child.name);
    expect(linkOps(v, 'public.parent', 'id', 'public.parent', 'ref', '1:N')).toEqual({ error: expect.stringContaining('coincide con N:1') });
    expect('ops' in linkOps(view([parent]), 'public.parent', 'ref', 'public.parent', 'id', 'N:1')).toBe(true);
  });

  it('on a header: the parent single-column primary key, or a new column in the child', () => {
    expect(fkOp(linkOps(v, 'public.child', 'ref', 'public.parent', undefined, 'N:1')).foreign_key!.ref_columns).toEqual(['id']);
    const noPk = t('nopk', { constraints: [] });
    const composite = t('comp', { constraints: [pk('id', 'code')] });
    expect(linkOps(view([child, noPk]), 'public.child', 'ref', 'public.nopk', undefined, 'N:1')).toEqual({ error: expect.stringContaining('trascina colonna su colonna') });
    expect(linkOps(view([child, composite]), 'public.child', 'ref', 'public.comp', undefined, '1:1')).toEqual({ error: expect.stringContaining('public.comp non ha una chiave primaria') });
    // 1:N onto the child header: new nullable column named after the parent, same type as the parent column.
    const taken = t('child', { columns: [column('id', 'bigint'), column('parent_code', 'int')] });
    const r = linkOps(view([parent, taken]), 'public.parent', 'code', 'public.child', undefined, '1:N') as { ops: unknown[] };
    expect(r.ops[0]).toEqual({ kind: 'Model', op: 'AddColumn', table: taken.name, column: column('parent_code_2', 'varchar(10)'), position: null });
    expect(fkOp(r).foreign_key).toMatchObject({ name: 'child_parent_code_2_fkey', columns: ['parent_code_2'], ref_columns: ['code'] });
    expect(linkOps(view([parent, taken]), 'public.parent', 'ref', 'public.child', undefined, '1:N')).toEqual({ error: expect.stringContaining('public.parent.ref non è chiave primaria') });
  });

  it('references a serial key with a plain integer, refuses a column pointing at itself, adds only the UNIQUE on an existing link', () => {
    for (const [serial, plain] of [['serial', 'integer'], ['BIGSERIAL', 'bigint'], ['smallserial', 'smallint'], ['serial8', 'bigint'], ['constructor', 'constructor']]) {
      const p = t('p', { columns: [column('id', serial, { not_null: true })] });
      const r = linkOps(view([p, t('c')]), 'public.p', 'id', 'public.c', undefined, '1:N') as { ops: { column?: { data_type: string } }[] };
      expect(r.ops[0].column!.data_type).toBe(plain);
    }
    expect(linkOps(view([parent]), 'public.parent', 'id', 'public.parent', undefined, 'N:1')).toEqual({ error: 'Una colonna non può fare riferimento a sé stessa.' });
    const linked = t('c6', { foreign_keys: [fk(['ref'])] });
    expect(linkOps(view([parent, linked]), 'public.c6', 'ref', 'public.parent', 'id', '1:1')).toEqual({
      ops: [{ kind: 'Model', op: 'AddConstraint', table: linked.name, constraint: uq('c6_ref_key', 'ref') }],
    });
    const oneToOne = t('c7', { foreign_keys: [fk(['ref'])], constraints: [pk('id'), uq('u', 'ref')] });
    expect(linkOps(view([parent, oneToOne]), 'public.c7', 'ref', 'public.parent', 'id', '1:1')).toEqual({ error: 'public.c7.ref punta già a public.parent.' });
  });
});
