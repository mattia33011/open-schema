import { describe, expect, it } from 'vitest';
import type { ConvertedStatement, Table } from '../api/bindings';
import { acceptedSql, altId, conflicts, counts, dbsProjects, freeSpot, ghostLayout, lineLevels, looksLikeDdl, resolutionsFor, sameStatements } from './importing';
import { nodeSize } from './model';

const table = (schema: string, name: string): Table => ({
  name: { schema, name }, columns: [{ name: 'id', data_type: 'bigint', not_null: true, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] }],
  constraints: [], foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [],
});
const st = (line: number, end_line: number, level: ConvertedStatement['level'], postgres = '', alts: string[] = []): ConvertedStatement => ({
  line, end_line, postgres, level, notes: [], alternatives: alts.map((sql) => ({ message: 'm', sql })),
});

describe('importing', () => {
  it('recognises DDL worth converting', () => {
    expect(looksLikeDdl('create table t (a int)')).toBe(true);
    expect(looksLikeDdl('ALTER TABLE t ADD x int')).toBe(true);
    expect(looksLikeDdl('CREATE UNIQUE INDEX i ON t (a)')).toBe(true);
    expect(looksLikeDdl('hello world')).toBe(false);
  });
  it('counts levels and finds conflicts', () => {
    expect(counts([st(1, 1, 'info'), st(2, 2, 'lost'), st(3, 3, 'lost')])).toEqual({ info: 1, warning: 0, lost: 2 });
    expect(conflicts([table('public', 'a'), table('public', 'b')], [table('public', 'b')])).toEqual(['public.b']);
  });
  it('joins converted statements and accepted alternatives only', () => {
    const s = [st(1, 1, 'lost', 'CREATE TABLE a ();', ['ALT1', 'ALT2']), st(2, 2, 'info'), st(3, 3, 'info', 'CREATE TABLE b ();')];
    expect(acceptedSql(s, new Set([altId(0, 1)]))).toBe('CREATE TABLE a ();\n\nALT2\n\nCREATE TABLE b ();');
    expect(acceptedSql(s, new Set())).toBe('CREATE TABLE a ();\n\nCREATE TABLE b ();');
  });
  it('lays ghosts out on the core grid, skipping kept tables', () => {
    const ts = ['a', 'b', 'c', 'd', 'e', 'f'].map((n) => table('public', n));
    const g = ghostLayout(ts, { x: 10, y: 20 }, new Set(['public.b']));
    expect([...g.entries()]).toEqual([
      ['public.a', { x: 10, y: 20 }], ['public.c', { x: 310, y: 20 }], ['public.d', { x: 610, y: 20 }], ['public.e', { x: 910, y: 20 }], ['public.f', { x: 10, y: 260 }],
    ]);
  });
  it('finds a free spot right of the diagram', () => {
    expect(freeSpot(new Map(), [])).toEqual({ x: 0, y: 0 });
    const t = table('public', 'a');
    expect(freeSpot(new Map([['public.a', { x: 100, y: 50 }], ['public.ghost', { x: 0, y: 10 }]]), [t])).toEqual({ x: 100 + nodeSize(t).w + 120, y: 10 });
  });
  it('marks each source line with its worst level', () => {
    const m = lineLevels([st(1, 3, 'warning'), st(3, 4, 'lost'), st(4, 5, 'info')]);
    expect([...m.entries()]).toEqual([[1, 'warning'], [2, 'warning'], [3, 'lost'], [4, 'lost'], [5, 'info']]);
  });
  it('keeps accepted alternatives only for the same statements', () => {
    const conv = (statements: ConvertedStatement[]) => ({ dialect: 'mysql' as const, statements, tables: [] });
    const a = conv([st(1, 1, 'info'), st(2, 3, 'lost', '', ['x'])]);
    expect(sameStatements(a, conv([st(1, 1, 'warning'), st(2, 3, 'lost', 'y', ['z'])]))).toBe(true);
    expect(sameStatements(a, undefined)).toBe(false);
    expect(sameStatements(a, conv([st(1, 1, 'info')]))).toBe(false);
    expect(sameStatements(a, conv([st(1, 1, 'info'), st(3, 4, 'lost', '', ['x'])]))).toBe(false);
    expect(sameStatements(a, conv([st(1, 1, 'info'), st(2, 3, 'lost')]))).toBe(false);
  });
  it('defaults every conflict to rename', () => {
    expect(resolutionsFor(['public.a', 'public.b'], { 'public.b': 'skip' })).toEqual({ 'public.a': 'rename', 'public.b': 'skip' });
  });
});

describe('dbsProjects', () => {
  it('one folder per file under open-schema/, names kept apart', () => {
    expect(dbsProjects('/r/repo/', ['/r/repo/a/Shop Model.dbs', '/r/repo/b/shop_model.dbs', '/r/repo/x/Shop Model.DBS'])).toEqual([
      { file: '/r/repo/a/Shop Model.dbs', dir: '/r/repo/open-schema/Shop_Model' },
      { file: '/r/repo/b/shop_model.dbs', dir: '/r/repo/open-schema/shop_model' },
      { file: '/r/repo/x/Shop Model.DBS', dir: '/r/repo/open-schema/Shop_Model-2' },
    ]);
    expect(dbsProjects('C:\\r\\repo', ['C:\\r\\repo\\m.dbs'])[0].dir).toBe('C:\\r\\repo\\open-schema\\m');
    expect(dbsProjects('/r', ['/r/.dbs'])[0].dir).toBe('/r/open-schema/modello');
  });
});
