// Pure logic of the datasource screens (Sync, Applica, Diff, configuration). No React, no IPC.
import type { Check, CompareChange, Datasource, Dialect, Plan, PlanOptions, Rebuild, CompareSide as Side, SslMode, Step, SyncChoice } from '../api/bindings';
import type { EnvView, Outcome, Status, StepOutcome } from '../api/core';
import { decimal, tr } from './lang';
import { shown } from './names';

/** Which way the arrows point: `db` = Sync (database → Project), `project` = Applica (Project → database). */
export type Source = 'db' | 'project';
/** What to do with a conflict: take the database version, keep the Project's, or leave it for now. */
export type Pick = 'db' | 'project' | 'skip';
export type Sign = '+' | '−' | '~';

const qname = (c: CompareChange) => (c.key.name.schema && c.key.name.schema !== c.key.name.name ? `${c.key.name.schema}.${c.key.name.name}` : c.key.name.name);
const table = (c: CompareChange) => `${c.key.name.schema}.${c.key.name.name}`;

/** Items the dialog can select: those that exist on its source side (conflicts are handled apart). */
export const items = (changes: CompareChange[], s: Source): CompareChange[] =>
  changes.filter((c) => c.side === 'TwoWay' || c.side === (s === 'db' ? 'Db' : 'Project'));
export const conflicts = (changes: CompareChange[]) => changes.filter((c) => c.side === 'Conflict');

const textOf = (c: CompareChange, s: Source) => (s === 'db' ? c.db : c.project);

/** `+` new on the target, `−` removed from it, `~` changed (a rename is always a change). */
export function sign(c: CompareChange, s: Source): Sign {
  if (c.rename) return '~';
  if (textOf(c, s) === null) return '−';
  return textOf(c, s === 'db' ? 'project' : 'db') === null ? '+' : '~';
}

export const SIGN_CLASS: Record<Sign, string> = { '+': 'add', '−': 'del', '~': 'mod' };

/** Counters of the header: `+ n aggiunte`, `− n rimosse`, `~ n modificate`. */
export function counters(changes: CompareChange[], s: Source) {
  const all = items(changes, s).map((c) => sign(c, s));
  return { added: all.filter((g) => g === '+').length, removed: all.filter((g) => g === '−').length, changed: all.filter((g) => g === '~').length, conflicts: conflicts(changes).length };
}

/** `full`: with the table name (lists that are not grouped by table). */
export function label(c: CompareChange, full = true): string {
  const p = c.key.part, t = shown(table(c));
  const prefix = full ? `${t} · ` : '';
  switch (p.kind) {
    case 'Table': return c.rename ? `${shown(c.rename.from)} → ${t}` : t;
    case 'Column': return tr('{0}colonna {1}{2}', '{0}column {1}{2}', prefix, c.rename ? `${c.rename.from} → ` : '', p.name);
    case 'Constraint': return tr('{0}vincolo {1}', '{0}constraint {1}', prefix, p.name);
    case 'ForeignKey': return tr('{0}chiave esterna {1}', '{0}foreign key {1}', prefix, p.name);
    case 'Index': return tr('{0}indice {1}', '{0}index {1}', prefix, p.name);
    case 'Props': return tr('{0}commento e proprietario', '{0}comment and owner', prefix);
    case 'Grants': return tr('{0}permessi', '{0}permissions', prefix);
    case 'TablePart':
      if (p.object === 'row-security') return tr('{0}sicurezza delle righe', '{0}row level security', prefix);
      if (p.object === 'rule') return tr('{0}regola {1}', '{0}rule {1}', prefix, p.name);
      if (p.object === 'statistics') return tr('{0}statistiche {1}', '{0}statistics {1}', prefix, p.name);
      return tr('{0}policy {1}', '{0}policy {1}', prefix, p.name);
    case 'Object': return `${p.object} ${shown(qname(c))}`;
  }
}

export interface Group { key: string; title: string; hint?: string; changes: CompareChange[] }

/** The list of a Sync or Applica dialog: added tables, removed tables, per-table changes, other objects. */
export function groups(changes: CompareChange[], s: Source): Group[] {
  const list = items(changes, s);
  const tables = list.filter((c) => c.key.part.kind === 'Table');
  const out: Group[] = [
    s === 'db'
      ? { key: 'added', title: tr('Tabelle aggiunte nel database', 'Tables added in the database'), changes: tables.filter((c) => c.db !== null) }
      : { key: 'added', title: tr('Tabelle da creare nel database', 'Tables to create in the database'), changes: tables.filter((c) => c.project !== null) },
    s === 'db'
      ? { key: 'removed', title: tr('Tabelle rimosse dal database', 'Tables removed from the database'), hint: tr('Presenti nel Progetto, non trovate nel database: se importate, vengono rimosse dal Progetto.', 'In the Project but not found in the database: if imported, they are removed from the Project.'), changes: tables.filter((c) => c.db === null) }
      : { key: 'removed', title: tr('Tabelle da eliminare dal database', 'Tables to drop from the database'), hint: tr('Presenti nel database, non nel Progetto: eliminarle perde i dati.', 'In the database but not in the Project: dropping them loses their data.'), changes: tables.filter((c) => c.project === null) },
  ];
  const perTable = new Map<string, CompareChange[]>();
  for (const c of list) if (!['Table', 'Object'].includes(c.key.part.kind)) perTable.set(table(c), [...(perTable.get(table(c)) ?? []), c]);
  for (const [t, cs] of perTable) out.push({ key: `table:${t}`, title: shown(t), changes: cs });
  out.push({ key: 'objects', title: tr('Altri oggetti', 'Other objects'), changes: list.filter((c) => c.key.part.kind === 'Object') });
  return out.filter((g) => g.changes.length);
}

/** The changes of each DB schema (alphabetical), for the dialogs that group by schema. */
export function bySchema(changes: CompareChange[]): { schema: string; changes: CompareChange[] }[] {
  const m = new Map<string, CompareChange[]>();
  for (const c of changes) m.set(c.key.name.schema, [...(m.get(c.key.name.schema) ?? []), c]);
  return [...m].sort(([a], [b]) => a.localeCompare(b)).map(([schema, cs]) => ({ schema, changes: cs }));
}

/** Diff (read-only): everything, by side. */
export function bySide(changes: CompareChange[]): { side: Side; title: string; changes: CompareChange[] }[] {
  const titles: [Side, string][] = [['Project', tr('Solo nel Progetto (da applicare al database)', 'Only in the Project (to apply to the database)')], ['Db', tr('Solo nel database (da importare)', 'Only in the database (to import)')], ['Conflict', tr('Conflitti', 'Conflicts')], ['TwoWay', tr('Da allineare (senza una base di confronto)', 'To align (without a baseline)')]];
  return titles.map(([side, title]) => ({ side, title, changes: changes.filter((c) => c.side === side) })).filter((g) => g.changes.length);
}

/** Default selection: everything, except (first Sync, no baseline) removals and blocked items; Applica never takes by itself what may be the same. */
export function defaultSelection(changes: CompareChange[], s: Source, first: boolean): Set<string> {
  // First contact: what only one side has is never preselected to be removed (Sync: from the Project; Applica: from the database).
  const removal = (c: CompareChange) => (s === 'db' ? first && c.db === null : c.side === 'TwoWay' && c.project === null);
  return new Set(items(changes, s).filter((c) => !c.blocked && !removal(c) && !(s === 'project' && c.maybe_same)).map((c) => c.id));
}

/** Path matched by the `ignore` globs (same as `ItemKey::path` in the core). */
export function ignorePath(c: CompareChange): string {
  const p = c.key.part, q = c.key.name;
  switch (p.kind) {
    case 'Column': return `${table(c)}.${p.name}`;
    case 'Constraint': case 'ForeignKey': case 'Index': return `${table(c)}:${p.name}`;
    case 'Object': return qname(c);
    default: return `${q.schema}.${q.name}`;
  }
}

/** The core's argument for `sync_import`. Ignored items are left out; `split` only counts for imported items. */
export function syncChoice(changes: CompareChange[], selected: Set<string>, picks: Record<string, Pick>, split: Set<string>, ignored: Set<string>): SyncChoice {
  const imp = [...items(changes, 'db').filter((c) => selected.has(c.id)), ...conflicts(changes).filter((c) => picks[c.id] === 'db')].map((c) => c.id).filter((id) => !ignored.has(id));
  return {
    import: imp,
    keep_project: conflicts(changes).filter((c) => picks[c.id] === 'project' && !ignored.has(c.id)).map((c) => c.id),
    split: imp.filter((id) => split.has(id)),
  };
}

/** Ids for `plan_build`: the chosen items, and the conflicts where the Project wins. Blocked ones never. */
export function planSelection(changes: CompareChange[], selected: Set<string>, picks: Record<string, Pick>): string[] {
  return [...items(changes, 'project').filter((c) => selected.has(c.id)), ...conflicts(changes).filter((c) => picks[c.id] === 'project')].filter((c) => !c.blocked).map((c) => c.id);
}

export const destructiveSteps = (plan: Plan): Step[] => plan.steps.filter((s) => s.destructive);
/** Items that lose data. A table made again has one step for many of them: only the ones to blame. */
export const destructiveItems = (plan: Plan): string[] => {
  const again = new Set(plan.rebuilds.map((r) => r.item));
  const own = destructiveSteps(plan).flatMap((s) => (s.item && !again.has(s.item) ? [s.item] : []));
  return [...new Set([...own, ...plan.rebuilds.flatMap((r) => r.loses), ...plan.checks.filter((c) => !c.blocks && c.rows !== 0).map((c) => c.item)])];
};

/** The checks that stop Apply: rows to correct first. */
export const blocking = (plan: Plan): Check[] => plan.checks.filter((c) => c.blocks && c.rows !== 0);

/** `kind:schema.name` as it is shown: the change when there is one, or else its own name. */
export function itemLabel(id: string, changes: CompareChange[], full = true): string {
  const c = changes.find((x) => x.id === id);
  if (c) return label(c, full);
  const [kind, ...name] = id.split(':');
  return kind === 'table' ? shown(name.join(':')) : `${kind} ${shown(name.join(':'))}`;
}

/** `item`: the id of the table, which is also the key of its group. */
export interface TableNotes { item: string; rebuild?: Rebuild; checks: Check[] }

/** What the plan says of each table: why it is made again, and its rows to correct. */
export function tableNotes(plan: Plan, changes: CompareChange[]): TableNotes[] {
  const out = new Map<string, TableNotes>();
  const of = (item: string) => out.get(item) ?? out.set(item, { item, checks: [] }).get(item)!;
  for (const r of plan.rebuilds) of(r.item).rebuild = r;
  for (const c of blocking(plan)) {
    const change = changes.find((x) => x.id === c.item);
    of(`table:${change ? table(change) : `${c.table.schema}.${c.table.name}`}`).checks.push(c);
  }
  return [...out.values()];
}

/** Where the backup will be: beside the database, with the date in its name. */
export const backupPath = (path: string): string => path.replace(/([^\\/]+?)(\.[^.\\/]*)?$/, '$1.backup-…$2');

/** `38 MB` */
export function size(bytes: number): string {
  const units = ['B', 'kB', 'MB', 'GB', 'TB'];
  const n = Math.min(units.length - 1, Math.floor(Math.log10(Math.max(bytes, 1)) / 3));
  const v = bytes / 1000 ** n;
  return `${decimal(v < 10 && n ? v.toFixed(1) : v.toFixed(0))} ${units[n]}`;
}

export interface OutcomeRow { name: string; rebuilt: boolean; changes: number; status: Status; ms: number; rows: number | null; errors: string[] }

/** The outcome by table, for a database where everything is done or nothing is. The steps of the plan itself are left out, unless they fail. */
export function outcomeRows(o: Outcome, plan: Plan, changes: CompareChange[]): OutcomeRow[] {
  const out = new Map<string, OutcomeRow & { items: Set<string> }>();
  const order: Status[] = ['Ok', 'RolledBack', 'Skipped', 'Failed'];
  for (const s of o.steps) {
    if (!s.item && s.status !== 'Failed') continue;
    const again = plan.rebuilds.find((r) => r.item === s.item);
    const change = changes.find((c) => c.id === s.item);
    const name = !s.item ? s.sql.split('\n')[0] : again ? again.table : change && change.key.part.kind !== 'Object' ? shown(table(change)) : itemLabel(s.item, changes);
    const row = out.get(name) ?? { name, rebuilt: false, changes: 0, status: 'Ok' as Status, ms: 0, rows: null, errors: [], items: new Set<string>() };
    out.set(name, row);
    if (again) { row.rebuilt = true; row.rows = again.rows; }
    for (const i of again ? again.items : s.item ? [s.item] : []) row.items.add(i);
    row.changes = row.items.size;
    if (order.indexOf(s.status) > order.indexOf(row.status)) row.status = s.status;
    row.ms += s.ms;
    if (s.error) row.errors.push(s.error);
  }
  return [...out.values()].map(({ name, rebuilt, changes: n, status, ms, rows, errors }) => ({ name, rebuilt, changes: n, status, ms, rows, errors }));
}

/** Whether nothing of the plan stayed in the database. */
export const undone = (o: Outcome): boolean => !o.ok && !o.steps.some((s) => s.phase === 'inside' && s.status === 'Ok');

export interface ScriptLine { n: number; text: string; mark?: 'destructive' }

/** Numbers the script and marks the statements that follow a `-- DISTRUTTIVA:` (`-- DESTRUCTIVE:`) comment. */
export function scriptLines(script: string): ScriptLine[] {
  let marked = false;
  return script.split('\n').map((text, i) => {
    if (/^-- (DISTRUTTIVA|DESTRUCTIVE)/.test(text)) marked = true;
    const line: ScriptLine = { n: i + 1, text, mark: marked ? 'destructive' : undefined };
    if (marked && text.endsWith(';')) marked = false;
    return line;
  });
}

/** Whether a protected environment may be run: the typed text must be the database name. */
export const confirmOk = (typed: string, database: string) => typed === database;

/** "Esegui" gate: read-only, protected confirmation and destructive confirmation. */
/** Identity of what a plan is built from: the plan on screen is current only while this is unchanged. */
export function inputsKey(selected: Set<string>, picks: Record<string, Pick>, options: PlanOptions): string {
  return JSON.stringify([[...selected].sort(), Object.entries(picks).sort(), options]);
}

export function canRun(p: { steps: number; readOnly: boolean; protected: boolean; typed: string; database: string; destructive: boolean; confirmed: boolean; blocked?: boolean }): boolean {
  return p.steps > 0 && !p.blocked && !p.readOnly && (!p.protected || confirmOk(p.typed, p.database)) && (!p.destructive || p.confirmed);
}

export const STATUS_LABEL = (): Record<Status, string> => ({ Ok: tr('Eseguita', 'Done'), Failed: tr('Fallita', 'Failed'), Skipped: tr('Non eseguita', 'Not run'), RolledBack: tr('Annullata (rollback)', 'Rolled back') });

/** The phase of each statement, for the plans that need work before the transaction; the others are read as always. */
export function phaseLabel(o: Outcome, s: StepOutcome): string {
  if (s.phase === 'inside' || !o.steps.some((x) => x.phase === 'before')) return '';
  return s.phase === 'before' ? tr('prima della transazione', 'before the transaction') : tr('dopo la transazione', 'after the transaction');
}

/** `1,84 s` / `412 ms`. */
export const duration = (ms: number) => (ms >= 1000 ? `${decimal(+(ms / 1000).toFixed(2))} s` : `${ms} ms`);
/** `0,6 s` for the header of Sync: one decimal. */
export const seconds = (ms: number) => `${decimal((ms / 1000).toFixed(1))} s`;
export const clock = (d: Date) => `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}`;
const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/** The line under the title of the outcome screen. */
export function outcomeSummary(o: Outcome, singleTransaction: boolean): string {
  const count = (s: Status) => o.steps.filter((x) => x.status === s).length;
  const notices = o.steps.reduce((n, x) => n + x.notices.length, 0);
  if (o.ok) {
    return [`${plural(count('Ok'), tr('istruzione eseguita', 'statement run'), tr('istruzioni eseguite', 'statements run'))} in ${duration(o.ms)}`, notices ? plural(notices, tr('avviso', 'warning'), tr('avvisi', 'warnings')) : '', singleTransaction ? tr('transazione confermata', 'transaction committed') : ''].filter(Boolean).join(' · ');
  }
  return [tr('Esecuzione interrotta: {0} eseguite, {1} fallita, {2} non eseguite', 'Run stopped: {0} done, {1} failed, {2} not run', count('Ok'), count('Failed'), count('Skipped')), o.verifications.some((v) => v.status === 'Failed') ? tr('verifica non riuscita', 'verification failed') : '', count('RolledBack') ? tr('modifiche annullate (rollback)', 'changes rolled back') : ''].filter(Boolean).join(' · ');
}

export const ruleLines = (text: string) => text.split('\n').map((l) => l.trim()).filter(Boolean);

/** `logico = reale` lines. Returns the map, or the first malformed line. */
export function parseRoles(text: string): { map: Record<string, string> } | { error: string } {
  const map: Record<string, string> = {};
  for (const l of ruleLines(text)) {
    const [k, ...rest] = l.split('=');
    const a = k.trim(), b = rest.join('=').trim();
    if (!rest.length || !a || !b) return { error: tr('Ruolo non valido: «{0}» (scrivi logico = reale)', 'Invalid role: “{0}” (write logical = actual)', l) };
    map[a] = b;
  }
  return { map };
}
export const formatRoles = (m: Record<string, string> | undefined) => Object.entries(m ?? {}).map(([k, v]) => `${k} = ${v}`).join('\n');

/** The datasource form: every field as typed. */
export interface Form {
  dialect: Dialect; id: string; name: string; /** The file, for the databases that are one. */ path: string; host: string; port: string; database: string; user: string; ssl: SslMode; ssl_root_cert: string;
  ssh: boolean; ssh_host: string; ssh_user: string; ssh_port: string;
  read_only: boolean; ai_access: boolean; roles: string; ignore_owner: boolean; ignore_grants: boolean; include: string; exclude: string;
}

export const SSL_MODES: SslMode[] = ['disable', 'prefer', 'require', 'verify-ca', 'verify-full'];

export function formOf(d?: Datasource, dialect: Dialect = 'postgres'): Form {
  return {
    dialect: d?.dialect ?? dialect,
    id: d?.id ?? '', name: d?.name ?? '', path: d?.path ?? '', host: d?.host || 'localhost', port: String(d?.port ?? 5432), database: d?.database ?? '', user: d?.user ?? '',
    ssl: d?.ssl ?? 'prefer', ssl_root_cert: d?.ssl_root_cert ?? '',
    ssh: !!d?.ssh, ssh_host: d?.ssh?.host ?? '', ssh_user: d?.ssh?.user ?? '', ssh_port: d?.ssh?.port ? String(d.ssh.port) : '',
    read_only: !!d?.read_only, ai_access: !!d?.ai_access, roles: formatRoles(d?.role_map), ignore_owner: !!d?.ignore_owner, ignore_grants: !!d?.ignore_grants,
    include: (d?.include ?? []).join('\n'), exclude: (d?.exclude ?? []).join('\n'),
  };
}

const port = (v: string) => (/^\d+$/.test(v.trim()) && +v >= 1 && +v <= 65535 ? +v : undefined);

/** The `Datasource` the core expects, or a message (the core validates the rest). `server`: the database is on a server, not in a file. */
export function datasourceOf(f: Form, base?: Datasource, server = true): Datasource | string {
  const common = { id: f.id.trim(), name: f.name.trim(), dialect: f.dialect, read_only: f.read_only, ai_access: f.ai_access, include: ruleLines(f.include), exclude: ruleLines(f.exclude) };
  // What only a server has keeps the values of an empty datasource: the core refuses others.
  if (!server) return { ...common, path: f.path.trim(), host: '', port: 5432, database: '', user: '', ssl: 'prefer', ssh: null };
  const p = port(f.port);
  if (p === undefined) return tr('La porta deve essere un numero da 1 a 65535.', 'The port must be a number from 1 to 65535.');
  const roles = parseRoles(f.roles);
  if ('error' in roles) return roles.error;
  let ssh: Datasource['ssh'] = null;
  if (f.ssh) {
    const sp = f.ssh_port.trim() ? port(f.ssh_port) : null;
    if (sp === undefined) return tr('La porta SSH deve essere un numero da 1 a 65535.', 'The SSH port must be a number from 1 to 65535.');
    ssh = { host: f.ssh_host.trim(), user: f.ssh_user.trim() || null, port: sp };
  }
  return {
    ...base, ...common, host: f.host.trim(), port: p, database: f.database.trim(), user: f.user.trim(),
    ssl: f.ssl, ssl_root_cert: f.ssl_root_cert.trim() || null, ssh,
    role_map: roles.map, ignore_owner: f.ignore_owner, ignore_grants: f.ignore_grants,
  };
}

/** The environment to show: the remembered one if it still exists, else the first with a datasource, else the first. */
export const pickEnv = (envs: EnvView[], saved?: string): EnvView | undefined => envs.find((e) => e.name === saved) ?? envs.find((e) => e.datasource) ?? envs[0];
export const envDot = (e: { color: string | null; protected: boolean }) => e.color?.toLowerCase() ?? (e.protected ? 'var(--red)' : 'var(--faint)');

/** The datasources an environment can use: those of the Project's kind of database, and the one it already has. */
export const linkable = (all: Datasource[], project: Dialect, current?: string | null): Datasource[] =>
  all.filter((d) => (d.dialect ?? project) === project || d.id === current);

/** Where a datasource points to, in a few words: `localhost/shop_dev`, or the name of the file. */
export const placeOf = (d: Datasource): string => d.path ? d.path.split(/[\\/]/).pop()! : [d.host, d.database].filter(Boolean).join('/');

/** The colours offered for an environment: the default ones first. */
export const ENV_COLORS = (): [color: string, name: string][] => [
  ['#4fc48d', tr('Verde', 'Green')], ['#8b9bff', tr('Blu', 'Blue')], ['#f2656f', tr('Rosso', 'Red')],
  ['#f0b429', tr('Giallo', 'Yellow')], ['#ff9364', tr('Arancione', 'Orange')], ['#c58cf5', tr('Viola', 'Purple')],
];

/** What is wrong with the environments being edited: every one needs a name, and its own. */
export function envError(envs: { name: string }[]): string | undefined {
  const names = envs.map((e) => e.name.trim());
  if (names.some((n) => !n)) return tr('Ogni ambiente ha bisogno di un nome', 'Every environment needs a name');
  const twice = names.find((n, i) => names.indexOf(n) !== i);
  return twice && tr('Ci sono due ambienti con il nome {0}', 'Two environments are named {0}', twice);
}

/** Gives environment `i` the datasource `id`: one datasource serves one environment, so the others lose it. */
export const linkOnce = <E extends { datasource: string | null }>(envs: E[], i: number, id: string | null): E[] =>
  envs.map((e, j) => (j === i ? { ...e, datasource: id } : id && e.datasource === id ? { ...e, datasource: null } : e));
