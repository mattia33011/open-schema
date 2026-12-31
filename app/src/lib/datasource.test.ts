import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import type { Check, CompareChange, Datasource, Part, Plan, CompareSide as Side, Step } from '../api/bindings';
import type { EnvView, Outcome, StepOutcome } from '../api/core';
import {
  backupPath, blocking, bySchema, bySide, canRun, clock, confirmOk, conflicts, counters, datasourceOf, defaultSelection, destructiveItems, inputsKey, destructiveSteps, duration, ENV_COLORS, envDot, envError, formatRoles, formOf, groups, ignorePath,
  itemLabel, items, label, linkable, linkOnce, outcomeRows, outcomeSummary, parseRoles, phaseLabel, pickEnv, placeOf, planSelection, ruleLines, scriptLines, seconds, sign, size, STATUS_LABEL, syncChoice, tableNotes, undone,
} from './datasource';
import { showSchemas } from './names';
import real from '../e2e/sqlite_apply.json';

const ch = (id: string, part: Part, side: Side, project: string | null, db: string | null, extra: Partial<CompareChange> = {}, name = { schema: 'shop', name: 'orders' }): CompareChange =>
  ({ id, key: { name, part }, side, project, db, rename: null, blocked: null, maybe_same: false, ...extra });

const added = ch('table:shop.coupons', { kind: 'Table' }, 'Db', null, 'CREATE TABLE', {}, { schema: 'shop', name: 'coupons' });
const removed = ch('table:shop.old', { kind: 'Table' }, 'Db', 'CREATE TABLE', null, {}, { schema: 'shop', name: 'old' });
const renamed = ch('table:shop.new', { kind: 'Table' }, 'Db', 'a', 'b', { rename: { from: 'shop.was', proposed: true } }, { schema: 'shop', name: 'new' });
const col = ch('column:shop.orders.total', { kind: 'Column', name: 'total' }, 'Db', 'numeric(10,2)', 'numeric(12,2)');
const colRen = ch('column:shop.orders.b', { kind: 'Column', name: 'b' }, 'TwoWay', 'x', 'x', { rename: { from: 'a', proposed: false } });
const con = ch('constraint:shop.orders:c', { kind: 'Constraint', name: 'c' }, 'Project', 'CHECK', null);
const fk = ch('fk:shop.orders:f', { kind: 'ForeignKey', name: 'f' }, 'Project', 'FK', 'FK2');
const idx = ch('index:shop.orders:i', { kind: 'Index', name: 'i' }, 'Project', 'IDX', null, { blocked: 'Errori di lint' });
const props = ch('props:shop.orders', { kind: 'Props' }, 'Db', 'a', 'b');
const grants = ch('grants:shop.orders', { kind: 'Grants' }, 'Db', 'a', 'b');
const view = ch('view:shop.v', { kind: 'Object', object: 'view' }, 'Db', 'a', null, {}, { schema: 'shop', name: 'v' });
const ext = ch('extension:pg_trgm', { kind: 'Object', object: 'extension' }, 'Project', 'CREATE EXTENSION', null, {}, { schema: '', name: 'pg_trgm' });
const clash = ch('column:shop.orders.x', { kind: 'Column', name: 'x' }, 'Conflict', 'a', 'b');
const all = [added, removed, renamed, col, colRen, con, fk, idx, props, grants, view, ext, clash];

describe('items and signs', () => {
  it('selects by source side', () => {
    expect(items(all, 'db').map((c) => c.id)).toEqual([added, removed, renamed, col, colRen, props, grants, view].map((c) => c.id));
    expect(items(all, 'project').map((c) => c.id)).toEqual([colRen, con, fk, idx, ext].map((c) => c.id));
    expect(conflicts(all)).toEqual([clash]);
  });
  it('signs', () => {
    expect(sign(added, 'db')).toBe('+');
    expect(sign(removed, 'db')).toBe('−');
    expect(sign(col, 'db')).toBe('~');
    expect(sign(renamed, 'db')).toBe('~');
    expect(sign(con, 'project')).toBe('+');
    expect(sign(added, 'project')).toBe('−');
  });
  it('counts', () => {
    expect(counters(all, 'db')).toEqual({ added: 1, removed: 2, changed: 5, conflicts: 1 });
  });
});

describe('labels', () => {
  it('names every kind of part', () => {
    expect(label(added)).toBe('shop.coupons');
    expect(label(renamed)).toBe('shop.was → shop.new');
    expect(label(col)).toBe('shop.orders · colonna total');
    expect(label(col, false)).toBe('colonna total');
    expect(label(colRen, false)).toBe('colonna a → b');
    expect(label(con, false)).toBe('vincolo c');
    expect(label(fk, false)).toBe('chiave esterna f');
    expect(label(idx, false)).toBe('indice i');
    expect(label(props, false)).toBe('commento e proprietario');
    expect(label(grants, false)).toBe('permessi');
    expect(label(ch('policy:shop.orders:own', { kind: 'TablePart', object: 'policy', name: 'own' }, 'Db', 'a', 'b'))).toBe('shop.orders · policy own');
    expect(label(ch('rule:shop.orders:r', { kind: 'TablePart', object: 'rule', name: 'r' }, 'Db', 'a', 'b'))).toBe('shop.orders · regola r');
    expect(label(ch('statistics:shop.orders:st', { kind: 'TablePart', object: 'statistics', name: 'st' }, 'Db', 'a', 'b'), false)).toBe('statistiche st');
    expect(label(ch('row-security:shop.orders', { kind: 'TablePart', object: 'row-security', name: '' }, 'Db', 'a', 'b'), false)).toBe('sicurezza delle righe');
    expect(label(view)).toBe('view shop.v');
    expect(label(ext)).toBe('extension pg_trgm');
    expect(label(ch('schema:s', { kind: 'Object', object: 'schema' }, 'Db', 'a', null, {}, { schema: 's', name: 's' }))).toBe('schema s');
  });
});

describe('groups', () => {
  it('sync: added, removed, per table, objects', () => {
    const g = groups(all, 'db');
    expect(g.map((x) => x.key)).toEqual(['added', 'removed', 'table:shop.orders', 'objects']);
    expect(g[0].changes.map((c) => c.id)).toEqual([added.id, renamed.id]);
    expect(g[1].changes).toEqual([removed]);
    expect(g[2].changes.map((c) => c.id)).toEqual([col.id, colRen.id, props.id, grants.id]);
    expect(g[3].changes).toEqual([view]);
  });
  it('apply: titles follow the direction', () => {
    const create = { ...removed, side: 'Project' as const }, drop = { ...added, side: 'Project' as const, project: null };
    const g = groups([drop, create, con], 'project');
    expect(g.map((x) => x.title)).toEqual(['Tabelle da creare nel database', 'Tabelle da eliminare dal database', 'shop.orders']);
    expect(g[0].changes).toEqual([create]);
    expect(g[1].changes).toEqual([drop]);
  });
  it('by schema: alphabetical, every change in its own schema', () => {
    const s = bySchema(all);
    expect(s.map((x) => x.schema)).toEqual([...new Set(all.map((c) => c.key.name.schema))].sort());
    expect(s.flatMap((x) => x.changes)).toHaveLength(all.length);
    expect(bySchema([])).toEqual([]);
  });
  it('diff by side', () => {
    expect(bySide(all).map((g) => g.side)).toEqual(['Project', 'Db', 'Conflict', 'TwoWay']);
    expect(bySide([clash]).map((g) => g.title)).toEqual(['Conflitti']);
    expect(bySide([])).toEqual([]);
  });
});

describe('selection and choices', () => {
  it('first Sync leaves removals out, blocked items never selected', () => {
    expect([...defaultSelection(all, 'db', true)]).not.toContain(removed.id);
    expect([...defaultSelection(all, 'db', false)]).toContain(removed.id);
    expect([...defaultSelection(all, 'project', true)]).toContain(con.id);
    expect([...defaultSelection(all, 'project', false)]).not.toContain(idx.id);
    // First contact: what only the database has is not preselected for removal by Applica either.
    expect([...defaultSelection([ch('t', { kind: 'Table' }, 'TwoWay', null, 'x')], 'project', true)]).toEqual([]);
    expect([...defaultSelection([ch('t', { kind: 'Table' }, 'TwoWay', 'x', null)], 'project', true)]).toEqual(['t']);
    expect([...defaultSelection([ch('t', { kind: 'Table' }, 'Project', null, 'x')], 'project', false)]).toEqual(['t']);
  });
  it('a view that may be the same is not selected by Applica', () => {
    const v = ch('view:shop.w', { kind: 'Object', object: 'view' }, 'TwoWay', 'a', 'b', { maybe_same: true });
    expect([...defaultSelection([v], 'project', true)]).toEqual([]);
    expect([...defaultSelection([v], 'db', true)]).toEqual([v.id]);
    expect(planSelection([v], new Set([v.id]), {})).toEqual([v.id]);
  });
  it('ignore paths follow ItemKey::path', () => {
    expect(ignorePath(added)).toBe('shop.coupons');
    expect(ignorePath(col)).toBe('shop.orders.total');
    expect(ignorePath(con)).toBe('shop.orders:c');
    expect(ignorePath(fk)).toBe('shop.orders:f');
    expect(ignorePath(idx)).toBe('shop.orders:i');
    expect(ignorePath(props)).toBe('shop.orders');
    expect(ignorePath(view)).toBe('shop.v');
    expect(ignorePath(ext)).toBe('pg_trgm');
  });
  it('builds the Sync choice', () => {
    const c2 = ch('column:shop.orders.y', { kind: 'Column', name: 'y' }, 'Conflict', 'a', 'b');
    const c3 = ch('column:shop.orders.z', { kind: 'Column', name: 'z' }, 'Conflict', 'a', 'b');
    const list = [added, renamed, col, clash, c2, c3];
    const choice = syncChoice(list, new Set([added.id, renamed.id, col.id]), { [clash.id]: 'db', [c2.id]: 'project', [c3.id]: 'skip' }, new Set([renamed.id, 'zzz']), new Set([col.id]));
    expect(choice).toEqual({ import: [added.id, renamed.id, clash.id], keep_project: [c2.id], split: [renamed.id] });
    expect(syncChoice(list, new Set(), {}, new Set(), new Set([c2.id]))).toEqual({ import: [], keep_project: [], split: [] });
    expect(syncChoice(list, new Set(), { [c2.id]: 'project' }, new Set(), new Set([c2.id])).keep_project).toEqual([]);
  });
  it('builds the plan selection', () => {
    expect(planSelection(all, new Set([con.id, idx.id, fk.id]), { [clash.id]: 'project' })).toEqual([con.id, fk.id, clash.id]);
    expect(planSelection(all, new Set(), { [clash.id]: 'db' })).toEqual([]);
  });
});

describe('plans', () => {
  const step = (item: string | null, destructive: boolean, sql = 'x;'): Step => ({ sql, item, destructive, note: null, phase: 'inside', restores: false, impact: null });
  const plan: Plan = { steps: [step('a', true), step(null, true), step('a', true), step('b', false)], excluded: [], verifications: [], rebuilds: [], checks: [], backup: false };
  it('finds destructive steps and their items', () => {
    expect(destructiveSteps(plan)).toHaveLength(3);
    expect(destructiveItems(plan)).toEqual(['a']);
  });
  it('marks the lines of destructive statements', () => {
    const lines = scriptLines('-- head\n\n-- DISTRUTTIVA: perde dati\nALTER TABLE t\n  DROP COLUMN c;\n\nSELECT 1;');
    expect(lines.map((l) => l.mark)).toEqual([undefined, undefined, 'destructive', 'destructive', 'destructive', undefined, undefined]);
    expect(lines[0]).toEqual({ n: 1, text: '-- head', mark: undefined });
  });
  it('gates Esegui', () => {
    const base = { steps: 2, readOnly: false, protected: false, typed: '', database: 'shop_dev', destructive: false, confirmed: false };
    expect(canRun(base)).toBe(true);
    expect(canRun({ ...base, steps: 0 })).toBe(false);
    expect(canRun({ ...base, readOnly: true })).toBe(false);
    expect(canRun({ ...base, protected: true })).toBe(false);
    expect(canRun({ ...base, protected: true, typed: 'shop_dev' })).toBe(true);
    expect(canRun({ ...base, destructive: true })).toBe(false);
    expect(canRun({ ...base, destructive: true, confirmed: true })).toBe(true);
    expect(confirmOk('shop', 'shop_dev')).toBe(false);
  });
});

describe('outcome', () => {
  const so = (status: StepOutcome['status'], notices: string[] = []): StepOutcome => ({ sql: 'x;', item: null, phase: 'inside', status, ms: 1, rows: null, error: null, notices });
  it('formats times', () => {
    expect(duration(412)).toBe('412 ms');
    expect(duration(1840)).toBe('1,84 s');
    expect(duration(2000)).toBe('2 s');
    expect(seconds(600)).toBe('0,6 s');
    expect(clock(new Date(2026, 10, 12, 9, 5))).toBe('09:05');
    expect(STATUS_LABEL().RolledBack).toContain('rollback');
  });
  it('summarises a success', () => {
    const o: Outcome = { steps: [so('Ok'), so('Ok', ['n1', 'n2'])], ok: true, ms: 1840, verifications: [], backup: null, warning: null };
    expect(outcomeSummary(o, true)).toBe('2 istruzioni eseguite in 1,84 s · 2 avvisi · transazione confermata');
    expect(outcomeSummary({ steps: [so('Ok', ['n'])], ok: true, ms: 5, verifications: [], backup: null, warning: null }, false)).toBe('1 istruzione eseguita in 5 ms · 1 avviso');
    expect(outcomeSummary({ steps: [], ok: true, ms: 5, verifications: [], backup: null, warning: null }, false)).toBe('0 istruzioni eseguite in 5 ms');
  });
  it('summarises a failure', () => {
    expect(outcomeSummary({ steps: [so('RolledBack'), so('Failed'), so('Skipped')], ok: false, ms: 3, verifications: [], backup: null, warning: null }, true)).toBe('Esecuzione interrotta: 0 eseguite, 1 fallita, 1 non eseguite · modifiche annullate (rollback)');
    expect(outcomeSummary({ steps: [so('Ok'), so('Failed')], ok: false, ms: 3, verifications: [], backup: null, warning: null }, false)).toBe('Esecuzione interrotta: 1 eseguite, 1 fallita, 0 non eseguite');
  });
});

describe('outcome with phases', () => {
  const so = (phase: StepOutcome['phase'], status: StepOutcome['status']): StepOutcome => ({ sql: 'x;', item: null, phase, status, ms: 1, rows: null, error: null, notices: [] });
  const o: Outcome = { steps: [so('before', 'Ok'), so('inside', 'RolledBack'), so('after', 'Ok')], verifications: [{ what: 'righe', status: 'Failed', ms: 1, error: '2 righe' }], backup: '/x', ok: false, ms: 3, warning: null };
  it('says that a verification failed', () => {
    expect(outcomeSummary(o, true)).toBe('Esecuzione interrotta: 2 eseguite, 0 fallita, 0 non eseguite · verifica non riuscita · modifiche annullate (rollback)');
  });
  it('names the phase only when something runs before the transaction', () => {
    expect(o.steps.map((s) => phaseLabel(o, s))).toEqual(['prima della transazione', '', 'dopo la transazione']);
    const usual = { ...o, steps: o.steps.slice(1) };
    expect(usual.steps.map((s) => phaseLabel(usual, s))).toEqual(['', '']);
  });
});

describe('form', () => {
  it('parses role maps and glob lists', () => {
    expect(ruleLines(' a \n\n b ')).toEqual(['a', 'b']);
    expect(parseRoles('app = shop_app\n\n owner = a=b ')).toEqual({ map: { app: 'shop_app', owner: 'a=b' } });
    for (const bad of ['solo', '= x', 'x =']) expect(parseRoles(bad)).toHaveProperty('error');
    expect(formatRoles({ a: 'b', c: 'd' })).toBe('a = b\nc = d');
    expect(formatRoles(undefined)).toBe('');
  });
  const full: Datasource = {
    id: 'shop-dev', name: 'Shop', dialect: 'postgres', host: 'localhost', port: 5433, database: 'shop_dev', user: 'me', ssl: 'verify-full', ssl_root_cert: '/r.crt', keyring: true,
    ssh: { host: 'bastion', user: 'u', port: 2222 }, read_only: true, ai_access: true, role_map: { a: 'b' }, ignore_owner: true, ignore_grants: true, include: ['s.*'], exclude: ['s.tmp'],
  };
  it('round-trips a datasource through the form', () => {
    expect(datasourceOf(formOf(full), full)).toEqual(full);
  });
  it('has defaults for a new one', () => {
    const f = formOf();
    expect(f).toMatchObject({ host: 'localhost', port: '5432', ssl: 'prefer', ssh: false, ssh_port: '', roles: '' });
    const d = datasourceOf({ ...f, id: ' x ', database: 'd', user: 'u' });
    expect(d).toMatchObject({ id: 'x', port: 5432, ssh: null, ssl_root_cert: null, role_map: {}, include: [] });
  });
  it('a new one is of the dialect of the Project, and a file has no port or tunnel to check', () => {
    const f = { ...formOf(undefined, 'sqlite'), port: '', ssh: true, ssh_port: 'x' };
    expect(formOf(full, 'sqlite').dialect).toBe('postgres');
    expect(datasourceOf(f, undefined, false)).toMatchObject({ dialect: 'sqlite', ssh: null });
    expect(datasourceOf(f)).toMatch(/porta/i);
  });
  it('a file has its path alone, and nothing of a server', () => {
    const d = datasourceOf({ ...formOf(undefined, 'sqlite'), id: 'shop', path: ' ~/shop.db ', user: 'x', roles: 'oops', include: 'a*' }, undefined, false);
    expect(d).toEqual({ id: 'shop', name: '', dialect: 'sqlite', path: '~/shop.db', host: '', port: 5432, database: '', user: '', ssl: 'prefer', ssh: null, read_only: false, ai_access: false, include: ['a*'], exclude: [] });
    expect(formOf(d as Datasource)).toMatchObject({ path: '~/shop.db', host: 'localhost' });
  });
  it('ssh without user or port', () => {
    const d = datasourceOf({ ...formOf(), ssh: true, ssh_host: ' b ' });
    expect(d).toMatchObject({ ssh: { host: 'b', user: null, port: null } });
  });
  it('reports bad numbers and roles', () => {
    expect(datasourceOf({ ...formOf(), port: 'abc' })).toMatch(/porta/i);
    expect(datasourceOf({ ...formOf(), port: '70000' })).toMatch(/porta/i);
    expect(datasourceOf({ ...formOf(), ssh: true, ssh_port: '0' })).toMatch(/SSH/);
    expect(datasourceOf({ ...formOf(), roles: 'oops' })).toMatch(/Ruolo/);
  });
});

describe('environments', () => {
  const env = (name: string, datasource: string | null, extra: Partial<EnvView> = {}): EnvView => ({ name, datasource, color: null, protected: false, ...extra });
  it('picks the remembered one, then one with a datasource, then the first', () => {
    const envs = [env('dev', null), env('test', 'a'), env('prod', 'b')];
    expect(pickEnv(envs, 'prod')?.name).toBe('prod');
    expect(pickEnv(envs, 'gone')?.name).toBe('test');
    expect(pickEnv(envs)?.name).toBe('test');
    expect(pickEnv([env('dev', null)])?.name).toBe('dev');
    expect(pickEnv([])).toBeUndefined();
  });
  it('dot colour', () => {
    expect(envDot(env('a', null, { color: '#fff' }))).toBe('#fff');
    expect(envDot(env('a', null, { protected: true }))).toBe('var(--red)');
    expect(envDot(env('a', null))).toBe('var(--faint)');
  });
});

describe('inputsKey', () => {
  it('changes with selection, picks and options, not with order', () => {
    const o = { single_transaction: true, concurrently: false, not_valid: false, backup: true };
    expect(inputsKey(new Set(['b', 'a']), {}, o)).toBe(inputsKey(new Set(['a', 'b']), {}, o));
    expect(inputsKey(new Set(['a']), {}, o)).not.toBe(inputsKey(new Set(['a', 'b']), {}, o));
    expect(inputsKey(new Set(), {}, o)).not.toBe(inputsKey(new Set(), {}, { ...o, concurrently: true }));
    expect(inputsKey(new Set(), { x: 'project' }, o)).not.toBe(inputsKey(new Set(), {}, o));
  });
});

// The changes, the plans and the outcome are the ones of a real file: crates/sqlite/tests/app.rs.
describe('a database in a file', () => {
  const changes = real.changes as CompareChange[], outcome = real.outcome as Outcome;
  const every = changes.map((c) => c.id).sort();
  const planOf = (...out: string[]) => (real.plans as unknown as Record<string, { plan: Plan }>)[every.filter((i) => !out.some((o) => i.endsWith(o))).join(' ')].plan;
  beforeEach(() => showSchemas(false));
  afterEach(() => showSchemas(true));

  it('names are without the schema', () => {
    expect(changes.map((c) => label(c))).toEqual(['customer · colonna email', 'customer · colonna phone', 'customer · colonna points', 'order · colonna note', 'coupon']);
    expect(groups(changes, 'project').map((g) => g.title)).toEqual(['Tabelle da creare nel database', 'customer', 'order']);
    expect(itemLabel('table:main.customer', [])).toBe('customer');
    expect(itemLabel('trigger:main.customer', [])).toBe('trigger customer');
    expect(itemLabel(changes[0].id, changes)).toBe('customer · colonna email');
  });
  it('of a table made again only what loses data is left out', () => {
    expect(destructiveItems(planOf())).toEqual(['column:main.customer.phone']);
    expect(destructiveItems(planOf('phone'))).toEqual([]);
    const check: Check = { ...planOf('phone').checks[1], rows: 2 };
    expect(destructiveItems({ ...planOf('phone'), checks: [check] })).toEqual(['column:main.customer.points']);
  });
  it('the rows to correct are under their table, and stop Apply', () => {
    const [n, ...others] = tableNotes(planOf(), changes);
    expect(others).toEqual([]);
    expect([n.item, n.rebuild?.rows, n.checks.map((c) => c.message)]).toEqual(['table:main.customer', 3, ['2 righe di customer con NULL in email']]);
    expect(blocking(planOf('email', 'phone'))).toEqual([]);
    // Not counted is not known.
    expect(blocking({ ...planOf(), checks: [{ ...n.checks[0], rows: null }] })).toHaveLength(1);
    expect(tableNotes({ ...planOf(), rebuilds: [] }, []).map((t) => t.item)).toEqual(['table:main.customer']);
    expect(canRun({ steps: 1, readOnly: false, protected: false, typed: '', database: 'shop.db', destructive: false, confirmed: false, blocked: true })).toBe(false);
  });
  it('the outcome has one row for each table', () => {
    const rows = outcomeRows(outcome, planOf('email', 'phone'), changes);
    expect(rows).toEqual([
      { name: 'order', rebuilt: false, changes: 1, status: 'Ok', ms: 1, rows: null, errors: [] },
      { name: 'customer', rebuilt: true, changes: 1, status: 'Ok', ms: 6, rows: 3, errors: [] },
      { name: 'coupon', rebuilt: false, changes: 1, status: 'Ok', ms: 1, rows: null, errors: [] },
    ]);
    expect(undone(outcome)).toBe(false);
    const steps = outcome.steps.map((s, i) => ({ ...s, status: i === 0 ? 'Failed' as const : 'Skipped' as const, error: i === 0 ? 'boom' : null }));
    const failed = { ...outcome, ok: false, steps };
    expect(undone(failed)).toBe(true);
    expect(outcomeRows(failed, planOf('email', 'phone'), changes)[0]).toMatchObject({ name: 'PRAGMA foreign_keys = OFF;', changes: 0, status: 'Failed', errors: ['boom'] });
    const view: StepOutcome = { ...outcome.steps[1], item: 'view:main.v' };
    expect(outcomeRows({ ...outcome, steps: [view] }, planOf(), changes)[0].name).toBe('view v');
  });
  it('the backup is beside the database, with its size', () => {
    expect(['/data/shop.db', 'C:\\data\\shop.db', '/data.d/shop', '/d/a.b.db', '/d/.shop'].map(backupPath)).toEqual(['/data/shop.backup-….db', 'C:\\data\\shop.backup-….db', '/data.d/shop.backup-…', '/d/a.b.backup-….db', '/d/.shop.backup-…']);
    expect([0, 999, 4096, 38_200_000, 1_500_000_000].map(size)).toEqual(['0 B', '999 B', '4,1 kB', '38 MB', '1,5 GB']);
  });
});

describe('the datasources of an environment', () => {
  const pg: Datasource = { id: 'a', name: 'A', host: 'db.local', port: 5432, database: 'shop', user: 'dev', ssl: 'prefer' };
  const lite: Datasource = { ...pg, id: 'b', dialect: 'sqlite', host: '', database: '', path: 'C:\\data\\shop.db' };
  it('are those of the Project\'s kind of database, plus the one already linked', () => {
    expect(linkable([pg, lite], 'postgres').map((d) => d.id)).toEqual(['a']);
    expect(linkable([pg, lite], 'postgres', 'b').map((d) => d.id)).toEqual(['a', 'b']);
  });
  it('say where they point to', () => {
    expect(placeOf(pg)).toBe('db.local/shop');
    expect(placeOf(lite)).toBe('shop.db');
    expect(placeOf({ ...lite, path: '~/data/x.db' })).toBe('x.db');
  });
});

describe('environments being edited', () => {
  it('need a name each, and their own', () => {
    expect(envError([{ name: 'dev' }, { name: 'prod' }])).toBeUndefined();
    expect(envError([{ name: 'dev' }, { name: '  ' }])).toBe('Ogni ambiente ha bisogno di un nome');
    expect(envError([{ name: 'dev' }, { name: ' dev ' }])).toBe('Ci sono due ambienti con il nome dev');
  });
  it('share no datasource', () => {
    const envs = [{ datasource: 'a' }, { datasource: null }, { datasource: 'b' }];
    expect(linkOnce(envs, 1, 'a').map((e) => e.datasource)).toEqual([null, 'a', 'b']);
    expect(linkOnce(envs, 0, null).map((e) => e.datasource)).toEqual([null, null, 'b']);
  });
  it('offer the colours of the default ones first', () => {
    expect(ENV_COLORS().slice(0, 3).map(([c]) => c)).toEqual(['#4fc48d', '#8b9bff', '#f2656f']);
    expect(envDot({ color: '#4FC48D', protected: false })).toBe('#4fc48d');
  });
});
