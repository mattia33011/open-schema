import { afterEach, describe, expect, it, test } from 'vitest';
import type { ProjectView, Table } from '../api/bindings';
import { acceptsNull, relatedTables, textType, diagramFolders, folderError, movedPath, schemaColor, applyPatch, areaBox, cachedAutoLayout, column, createOps, diagramList, layoutOps, searchTables, fkColumns, flagsOf, freeName, freeSpot, autoLayout, layoutOf, MAIN_DIAGRAM, nameError, newDiagramPath, newTable, nodeSize, parseKey, placeOps, qkey, refColumns, schemasOf, tablesOf, tablesWithErrors, tkey, visibleColumns } from './model';
import { defaultSchema, hasSchemas, showSchemas, shown } from './names';
import { SQLITE } from '../e2e/dialects';
import { targetLabel } from './review';

const table = (schema: string, name: string, extra: Partial<Table> = {}): Table => ({
  name: { schema, name }, columns: [column('id', 'bigint', { not_null: true })], constraints: [], foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [], ...extra,
});
const fk = (to: string) => ({
  name: `fk_${to}`, columns: ['id'], ref_table: parseKey(to), ref_columns: [], on_delete: 'NoAction' as const, on_update: 'NoAction' as const,
  match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [],
});
const view = (tables: Table[], extra: Partial<ProjectView> = {}): ProjectView => ({
  root: '/p', name: 'p', tables, objects: [], diagrams: {}, issues: [], can_undo: false, can_redo: false, ...extra,
});

describe('keys', () => {
  test('qkey and parseKey round-trip, names may contain dots', () => {
    expect(qkey({ schema: 'store', name: 'a.b' })).toBe('store.a.b');
    expect(parseKey('store.a.b')).toEqual({ schema: 'store', name: 'a.b' });
    expect(parseKey('a.b.t', [table('a.b', 't')])).toEqual({ schema: 'a.b', name: 't' });
  });
});

describe('acceptsNull', () => {
  afterEach(() => showSchemas(true));
  const t = (type: string, key: string[], extra: Partial<Table> = {}) => table('main', 't', {
    columns: [column('id', type), column('b', 'text'), column('n', 'text', { not_null: true })],
    constraints: [{ name: 'pk', kind: { PrimaryKey: { columns: key } }, annotations: [] }], ...extra,
  });
  test('a column of the primary key cannot be NULL, whether the file says it or not', () => {
    const x = t('bigint', ['id', 'n']);
    expect(['id', 'b', 'n', 'gone'].map((c) => acceptsNull(x, c))).toEqual([false, true, false, true]);
  });
  test('on SQLite it can, except the rowid, STRICT and WITHOUT ROWID', () => {
    showSchemas(false);
    expect(acceptsNull(t('text', ['id']), 'id')).toBe(true);
    expect(acceptsNull(t('text', ['n']), 'n')).toBe(false);
    expect(acceptsNull(t('integer', ['id']), 'id')).toBe(false);
    expect(acceptsNull(t('INTEGER', ['id', 'b']), 'id')).toBe(true);
    for (const o of ['STRICT', 'without rowid']) expect(acceptsNull(t('text', ['id'], { native_options: [o] }), 'id')).toBe(false);
  });
});

describe('flags', () => {
  test('NN skips primary keys, UQ only for single-column unique, DF for defaults and generated', () => {
    const t = table('public', 't', {
      columns: [column('id', 'bigint', { not_null: true }), column('email', 'text', { not_null: true }), column('n', 'int', { default: '0' }), column('g', 'int', { generated: { expr: 'n * 2', stored: true } })],
      constraints: [
        { name: 'pk', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] },
        { name: 'uq', kind: { Unique: { columns: ['email'], nulls_not_distinct: false } }, annotations: [] },
        { name: 'uq2', kind: { Unique: { columns: ['id', 'n'], nulls_not_distinct: false } }, annotations: [] },
      ],
    });
    expect(flagsOf(t, 'id')).toEqual([]);
    expect(flagsOf(t, 'email')).toEqual(['NN', 'UQ']);
    expect(flagsOf(t, 'n')).toEqual(['DF']);
    expect(flagsOf(t, 'g')).toEqual(['DF']);
    expect(flagsOf(t, 'missing')).toEqual([]);
  });

  test('implicit FK target columns resolve to the primary key', () => {
    const target = table('public', 'a', { constraints: [{ name: 'pk', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }] });
    expect(refColumns([], target)).toEqual(['id']);
    expect(refColumns(['x'], target)).toEqual(['x']);
    expect(refColumns([], undefined)).toEqual([]);
  });
});

describe('patches', () => {
  test('replace, add and remove tables and diagrams, keep order stable', () => {
    const v = view([table('public', 'b'), table('public', 'a')], { diagrams: { 'diagrams/x.yaml': { diagram: 'x', show: 'columns', entities: [], areas: [], notes: [] } } });
    const changedA = table('public', 'a', { comment: 'new' });
    const out = applyPatch(v, { tables: [changedA, table('store', 'c')], removed_tables: [{ schema: 'public', name: 'b' }], diagrams: {}, removed_diagrams: ['diagrams/x.yaml'] }, { can_undo: true, can_redo: false });
    expect(out.tables.map((t) => qkey(t.name))).toEqual(['public.a', 'store.c']);
    expect(out.tables[0].comment).toBe('new');
    expect(out.diagrams).toEqual({});
    expect(out.can_undo).toBe(true);
  });
});

describe('more edges', () => {
  test('fk columns, patches without flags, layout without saved positions, fully blocked spot', () => {
    expect(fkColumns(table('public', 'b', { foreign_keys: [fk('public.a')] }))).toEqual(['id']);
    const v = view([table('public', 'a')], { can_undo: true });
    expect(applyPatch(v, { tables: [], removed_tables: [], diagrams: {}, removed_diagrams: [] }).can_undo).toBe(true);
    const issue = { severity: 'Error' as const, code: 'unknown-type', message: 'm', file: null, line: null, object: 'public.a.x', fix: 'timestamptz' };
    expect(applyPatch(v, { tables: [], removed_tables: [], objects: null, issues: [issue], diagrams: {}, removed_diagrams: [] }).issues).toEqual([issue]);
    expect(applyPatch(v, { tables: [], removed_tables: [], objects: null, issues: null, diagrams: {}, removed_diagrams: [] }).issues).toEqual(v.issues);
    expect(layoutOf([table('public', 'a')], []).get('public.a')).toEqual({ x: 20, y: 40 });
    const wall = [{ x: -10_000, y: -10_000, w: 20_000, h: 20_000 }];
    expect(freeSpot(wall, { w: 10, h: 10 }, { x: 5, y: 6 })).toEqual({ x: 5, y: 6 });
  });
});

describe('names', () => {
  test('validation', () => {
    expect(nameError('', [])).toMatch(/vuoto/);
    expect(nameError(' a', [])).toMatch(/spazi/);
    expect(nameError('à'.repeat(32), [])).toMatch(/63/); // 64 bytes
    expect(nameError('a', ['a'])).toMatch(/già/);
    expect(nameError('Ordini 2024', [])).toBeUndefined(); // quoted identifiers are fine
  });

  test('free names and new tables', () => {
    expect(freeName('x', [])).toBe('x');
    expect(freeName('x', ['x', 'x_2'])).toBe('x_3');
    const v = view([table('public', 'nuova_tabella')]);
    const t = newTable(v, 'public');
    expect(t.name.name).toBe('nuova_tabella_2');
    expect(t.constraints[0]).toEqual({ name: 'nuova_tabella_2_pkey', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] });
    expect(newTable(v, 'store').name.name).toBe('nuova_tabella');
  });

  test('schemas come from tables and objects, extensions excluded', () => {
    const v = view([table('store', 't')], { objects: [{ kind: 'view', name: { schema: 'rep', name: 'v' }, file: null }, { kind: 'extension', name: { schema: '', name: 'pg_trgm' }, file: null }] });
    expect(schemasOf(v)).toEqual(['public', 'rep', 'store']);
  });
});

describe('placement', () => {
  test('placeOps creates the diagram, then adds, then moves', () => {
    const v = view([table('public', 'a')]);
    expect(placeOps(v, 'public.a', { x: 1.4, y: 2.6 })).toEqual([
      { kind: 'Diagram', op: 'CreateDiagram', path: MAIN_DIAGRAM, name: 'Tutte le tabelle' },
      { kind: 'Diagram', op: 'AddEntities', path: MAIN_DIAGRAM, entities: [{ ref: 'public.a', x: 1, y: 3 }] },
    ]);
    const withDiagram = view(v.tables, { diagrams: { [MAIN_DIAGRAM]: { diagram: 'P', show: 'columns', entities: [{ ref: 'public.a', x: 0, y: 0 }], areas: [], notes: [] } } });
    expect(placeOps(withDiagram, 'public.a', { x: 5, y: 6 })).toEqual([{ kind: 'Diagram', op: 'MoveEntities', path: MAIN_DIAGRAM, moves: [['public.a', 5, 6]] }]);
    expect(placeOps(withDiagram, 'public.b', { x: 5, y: 6 })[0].op).toBe('AddEntities');
  });

  test('auto-layout puts referenced tables left, survives cycles, self-references and outside targets', () => {
    const a = table('public', 'a'), b = table('public', 'b', { foreign_keys: [fk('public.a'), fk('public.b'), fk('public.elsewhere')] });
    const c1 = table('public', 'c1', { foreign_keys: [fk('public.c2')] }), c2 = table('public', 'c2', { foreign_keys: [fk('public.c1')] });
    const pos = autoLayout([a, b, c1, c2]);
    expect(pos.get('public.a')!.x).toBeLessThan(pos.get('public.b')!.x);
    expect(pos.size).toBe(4);
    // No overlaps.
    const boxes = [a, b, c1, c2].map((t) => ({ ...pos.get(`public.${t.name.name}`)!, ...nodeSize(t) }));
    for (const p of boxes) for (const q of boxes) if (p !== q) expect(p.x + p.w <= q.x || q.x + q.w <= p.x || p.y + p.h <= q.y || q.y + q.h <= p.y).toBe(true);
    // Fewer rows shown, smaller nodes.
    expect(autoLayout([a], () => []).get('public.a')).toBeDefined();
  });

  test('tables without relations stay beside the others, in a grid', () => {
    const a = table('public', 'a'), b = table('public', 'b', { foreign_keys: [fk('public.a')] });
    const loose = Array.from({ length: 40 }, (_, i) => table('public', `loose_${i}`));
    const all = [...loose, a, b], pos = autoLayout(all);
    expect([...relatedTables(all)].sort()).toEqual(['public.a', 'public.b']);
    const right = pos.get('public.b')!.x + nodeSize(b).w;
    const boxes = loose.map((t) => ({ ...pos.get(tkey(t))!, ...nodeSize(t) }));
    expect(Math.min(...boxes.map((p) => p.x))).toBeGreaterThan(right);
    const w = Math.max(...boxes.map((p) => p.x + p.w)) - Math.min(...boxes.map((p) => p.x)), h = Math.max(...boxes.map((p) => p.y + p.h));
    expect(w).toBeGreaterThan(h); // not one long column
    for (const p of boxes) for (const q of boxes) if (p !== q) expect(p.x + p.w <= q.x || q.x + q.w <= p.x || p.y + p.h <= q.y || q.y + q.h <= p.y).toBe(true);
    expect(autoLayout(loose).get('public.loose_0')).toEqual({ x: 20, y: 40 });
  });

  test('the auto-layout is reused until a table without a position changes size', () => {
    const a = table('public', 'a'), b = table('public', 'b');
    const first = cachedAutoLayout([a, b]);
    expect(cachedAutoLayout([a, { ...b, comment: 'x' }])).toBe(first);
    expect(cachedAutoLayout([a, { ...b, columns: [...b.columns, column('z', 'text')] }])).not.toBe(first);
  });

  test('saved positions win, the rest goes to the right', () => {
    const a = table('public', 'a'), b = table('public', 'b');
    const pos = layoutOf([a, b], [{ ref: 'public.a', x: 100, y: 50 }]);
    expect(pos.get('public.a')).toEqual({ x: 100, y: 50 });
    expect(pos.get('public.b')!.x).toBeGreaterThan(100 + nodeSize(a).w);
  });

  test('free spot avoids overlaps', () => {
    const placed = [{ x: 20, y: 40, w: 200, h: 100 }];
    const p = freeSpot(placed, { w: 200, h: 100 }, { x: 20, y: 40 });
    expect(p.x >= 20 + 200 + 40 || p.y >= 40 + 100 + 40).toBe(true);
  });
});

const fkTo = (col: string) => ({ name: 'fk', columns: [col], ref_table: { schema: 'public', name: 'b' }, ref_columns: ['id'], on_delete: 'NoAction' as const, on_update: 'NoAction' as const, match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] });

describe('diagrams', () => {
  const t = (schema: string, name: string, cols = ['id']) => ({ ...table(schema, name), columns: cols.map((c) => column(c, 'bigint')) });
  it('lists the main diagram first, then the others by folder and name', () => {
    const v = view([], { diagrams: { 'diagrams/b/z.yaml': { diagram: 'Z', show: 'columns', entities: [], areas: [], notes: [] }, 'diagrams/b/y.yaml': { diagram: 'Y', show: 'columns', entities: [], areas: [], notes: [] }, 'diagrams/a.yaml': { diagram: 'A', show: 'columns', entities: [], areas: [], notes: [] }, [MAIN_DIAGRAM]: { diagram: 'P', show: 'columns', entities: [], areas: [], notes: [] } } } as never);
    expect(diagramList(v)).toEqual([
      { path: MAIN_DIAGRAM, name: 'Tutte le tabelle', folder: '' }, { path: 'diagrams/a.yaml', name: 'A', folder: '' }, { path: 'diagrams/b/y.yaml', name: 'Y', folder: 'b' }, { path: 'diagrams/b/z.yaml', name: 'Z', folder: 'b' },
    ]);
  });
  it('shows every table on the main diagram, the entities elsewhere', () => {
    const v = view([t('public', 'a'), t('public', 'b')], { diagrams: { 'diagrams/x.yaml': { diagram: 'X', show: 'columns', entities: [{ ref: 'public.b', x: 0, y: 0 }], areas: [], notes: [] } } } as never);
    expect(tablesOf(v, MAIN_DIAGRAM).length).toBe(2);
    expect(tablesOf(v, 'diagrams/x.yaml').map(tkey)).toEqual(['public.b']);
    expect(tablesOf(v, 'diagrams/missing.yaml')).toEqual([]);
  });
  it('picks free diagram file names', () => {
    const v = view([], { diagrams: { 'diagrams/vendite.yaml': {} } } as never);
    expect(newDiagramPath(v, 'Vendite')).toBe('diagrams/vendite-2.yaml');
    expect(newDiagramPath(v, 'Città & co.')).toBe('diagrams/citta-co.yaml');
    expect(newDiagramPath(v, '!!!')).toBe('diagrams/diagramma.yaml');
  });
  it('puts tables on other diagrams too', () => {
    const v = view([], { diagrams: {} } as never);
    expect(placeOps(v, 'public.a', { x: 1.4, y: 2 }, 'diagrams/x.yaml')).toEqual([
      { kind: 'Diagram', op: 'CreateDiagram', path: 'diagrams/x.yaml', name: 'Diagramma' },
      { kind: 'Diagram', op: 'AddEntities', path: 'diagrams/x.yaml', entities: [{ ref: 'public.a', x: 1, y: 2 }] },
    ]);
  });
  it('chooses visible columns by entity list or diagram mode', () => {
    const tb = { ...t('public', 'a', ['id', 'x', 'ref']), constraints: [{ name: 'pk', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }], foreign_keys: [{ ...fkTo('ref') }] };
    expect(visibleColumns(tb as Table, undefined, 'columns')).toEqual(['id', 'x', 'ref']);
    expect(visibleColumns(tb as Table, undefined, 'keys')).toEqual(['id', 'ref']);
    expect(visibleColumns(tb as Table, undefined, 'names')).toEqual([]);
    expect(visibleColumns(tb as Table, { ref: 'public.a', x: 0, y: 0, columns: ['x'] }, 'names')).toEqual(['x']);
    expect(nodeSize(tb as Table, ['x']).h).toBe(35 + 24);
  });
  it('draws areas around their tables', () => {
    const layout = new Map([['public.a', { x: 100, y: 100 }], ['public.b', { x: 400, y: 300 }]]);
    const size = (k: string) => (k === 'public.missing' ? undefined : { w: 200, h: 100 });
    expect(areaBox({ name: 'A', tables: ['public.a', 'public.b', 'public.missing'] }, layout, size)).toEqual({ x: 76, y: 48, w: 548, h: 376 });
    expect(areaBox({ name: 'A', tables: ['public.missing'] }, layout, size)).toBeUndefined();
  });
});

describe('canvas actions', () => {
  const t = (name: string, extra: Partial<Table> = {}) => table('public', name, { columns: [column('id', 'bigint'), column('ref', 'bigint'), column('code', 'text')], ...extra });
  it('lays out a diagram in one batch, creating it if needed', () => {
    const v = view([t('a'), t('b')], { diagrams: { 'diagrams/x.yaml': { diagram: 'X', show: 'columns', entities: [{ ref: 'public.a', x: 0, y: 0 }], areas: [], notes: [] } } } as never);
    const pos = new Map([['public.a', { x: 1.2, y: 2 }], ['public.b', { x: 3, y: 4.7 }]]);
    expect(layoutOps(v, 'diagrams/x.yaml', pos)).toEqual([
      { kind: 'Diagram', op: 'AddEntities', path: 'diagrams/x.yaml', entities: [{ ref: 'public.b', x: 3, y: 5 }] },
      { kind: 'Diagram', op: 'MoveEntities', path: 'diagrams/x.yaml', moves: [['public.a', 1, 2]] },
    ]);
    expect(layoutOps(v, MAIN_DIAGRAM, new Map([['public.a', { x: 0, y: 0 }]])).map((o) => o.op)).toEqual(['CreateDiagram', 'AddEntities']);
    expect(layoutOps(v, 'diagrams/new.yaml', new Map())[0]).toEqual({ kind: 'Diagram', op: 'CreateDiagram', path: 'diagrams/new.yaml', name: 'Diagramma' });
  });
  it('searches tables before columns, prefixes before substrings', () => {
    const ts = [t('orders'), t('customer_orders'), t('codes')];
    expect(searchTables(ts, '  ')).toEqual([]);
    expect(searchTables(ts, 'ord').map((h) => h.label)).toEqual(['public.orders', 'public.customer_orders']);
    expect(searchTables(ts, 'cod').map((h) => h.label)).toEqual(['public.codes', 'public.codes.code', 'public.customer_orders.code', 'public.orders.code']);
    expect(searchTables(ts, 'e', 2).length).toBe(2);
    expect(searchTables(ts, 'zzz')).toEqual([]);
  });
});

describe('first save of a diagram', () => {
  it('keeps every table where it is shown', () => {
    const v = view([], { diagrams: {} } as never);
    const current = new Map([['public.a', { x: 10.4, y: 20 }], ['public.new', { x: 0, y: 0 }]]);
    expect(placeOps(v, 'public.new', { x: 5, y: 6 }, MAIN_DIAGRAM, current)).toEqual([
      { kind: 'Diagram', op: 'CreateDiagram', path: MAIN_DIAGRAM, name: 'Tutte le tabelle' },
      { kind: 'Diagram', op: 'AddEntities', path: MAIN_DIAGRAM, entities: [{ ref: 'public.a', x: 10, y: 20 }] },
      { kind: 'Diagram', op: 'AddEntities', path: MAIN_DIAGRAM, entities: [{ ref: 'public.new', x: 5, y: 6 }] },
    ]);
    expect(createOps('diagrams/x.yaml')).toEqual([{ kind: 'Diagram', op: 'CreateDiagram', path: 'diagrams/x.yaml', name: 'Diagramma' }]);
  });
});

describe('folders and colours', () => {
  it('gives each schema one stable colour', () => {
    expect(schemaColor('public')).toBe('var(--schema-0)');
    expect(schemaColor('store')).toMatch(/^var\(--schema-[1-6]\)$/);
    expect(schemaColor('store')).toBe(schemaColor('store'));
  });
  it('lists the folders in use and moves a diagram between them', () => {
    const d = { diagram: 'x', entities: [] } as unknown as ProjectView['diagrams'][string];
    const v = view([], { diagrams: { 'diagrams/a.yaml': d, 'diagrams/erp/b.yaml': d, 'diagrams/erp/c.yaml': d, 'diagrams/crm/d.yaml': d } });
    expect(diagramFolders(v)).toEqual(['crm', 'erp']);
    expect(movedPath('diagrams/erp/b.yaml', '')).toBe('diagrams/b.yaml');
    expect(movedPath('diagrams/b.yaml', 'crm')).toBe('diagrams/crm/b.yaml');
    expect(newDiagramPath(v, 'B', 'erp')).toBe('diagrams/erp/b-2.yaml');
  });
  it('refuses a folder that leaves its place', () => {
    for (const ok of ['', 'erp', 'a/b-1_2.x']) expect(folderError(ok)).toBeUndefined();
    for (const bad of ['..', '.', 'a/../b', 'a//b', 'a b', '/a']) expect(folderError(bad)).toContain('non valida');
  });
});

describe('tables with errors', () => {
  const issue = (extra: Partial<ProjectView['issues'][number]>): ProjectView['issues'][number] => ({ severity: 'Error', code: 'x', message: '', file: null, line: null, object: null, fix: null, ...extra });
  const tables = [table('public', 'order'), table('store', 'order'), table('store', 'orders')];
  const bad = (extra: Parameters<typeof issue>[0]) => [...tablesWithErrors(tables, [issue(extra)])];
  test('only the table the error is about, not the ones with its name elsewhere', () => {
    expect(bad({ file: 'schema/store/order.sql' })).toEqual(['store.order']);
    expect(bad({ file: 'schema/store/views/order.sql' })).toEqual([]);
    expect(bad({ object: 'store.order' })).toEqual(['store.order']);
    expect(bad({ object: 'store.order.id', file: 'schema/all.sql' })).toEqual(['store.order']);
    expect(bad({ object: 'store.order', severity: 'Warning' })).toEqual([]);
  });
});

describe('a database without schemas', () => {
  afterEach(() => showSchemas(true));
  it('shows names alone, and only there', () => {
    expect([shown('main.orders'), defaultSchema()]).toEqual(['main.orders', 'public']);
    showSchemas(false);
    expect(hasSchemas()).toBe(false);
    expect([shown('main.orders'), shown('main.a.b'), shown('v_x'), defaultSchema()]).toEqual(['orders', 'a.b', 'v_x', 'main']);
    expect(targetLabel({ kind: 'Column', table: { schema: 'main', name: 'orders' }, name: 'id' })).toBe('orders.id');
  });
  it('a new table has the key of the database, and names as long as it takes', () => {
    const caps = SQLITE.capabilities;
    const v = { tables: [], objects: [] } as unknown as Parameters<typeof newTable>[0];
    expect(newTable(v, 'main', caps).columns).toEqual([column('id', 'INTEGER')]);
    expect([textType(caps), textType()]).toEqual(['TEXT', 'text']);
    expect(nameError('à'.repeat(32), [], caps.max_name)).toBeUndefined();
  });
});
