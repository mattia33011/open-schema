// Pure helpers over the core types (bindings.ts). No state, no IPC: covered by unit tests.
import dagre from '@dagrejs/dagre';
import type { Area, Capabilities, Column, Diagram, Entity, Issue, Op, Patch, ProjectView, QName, Show, Table } from '../api/bindings';
import { tr } from './lang';
import { defaultSchema, hasSchemas, shown } from './names';

export const MAIN_DIAGRAM = 'diagrams/main.yaml';

/** `--schema-0…6` in styles.css, one set per theme; 0 is for `public`. */
const SCHEMA_COLORS = 7;
/** One stable colour per schema name (same schema, same colour, in every diagram and session). */
export function schemaColor(schema: string): string {
  if (schema === 'public') return 'var(--schema-0)';
  let h = 0;
  for (const ch of schema) h = (h * 31 + ch.charCodeAt(0)) >>> 0;
  return `var(--schema-${1 + (h % (SCHEMA_COLORS - 1))})`;
}

export const qkey = (q: QName) => `${q.schema}.${q.name}`;
export const tkey = (t: Table) => qkey(t.name);

/** The name behind a key: a schema can have a dot too, so the table's own name comes first. */
export function parseKey(key: string, tables: Table[] = []): QName {
  const known = tables.find((t) => tkey(t) === key);
  if (known) return known.name;
  const i = key.indexOf('.');
  return { schema: key.slice(0, i), name: key.slice(i + 1) };
}

export const pkColumns = (t: Table): string[] =>
  t.constraints.flatMap((c) => ('PrimaryKey' in c.kind ? c.kind.PrimaryKey.columns : []));

/**
 * Whether a column can hold NULL. One of the primary key cannot, except on SQLite (the database without
 * schemas): there it can, unless the table is STRICT or WITHOUT ROWID or the column is the `rowid` itself.
 */
export function acceptsNull(t: Table, col: string): boolean {
  const c = t.columns.find((x) => x.name === col);
  if (!c) return true;
  const key = pkColumns(t);
  if (c.not_null || !key.includes(col)) return !c.not_null;
  const strict = (t.native_options ?? []).some((o) => /^(STRICT|WITHOUT ROWID)$/i.test(o));
  return !hasSchemas() && !strict && !(key.length === 1 && c.data_type.toUpperCase() === 'INTEGER');
}

export const fkColumns = (t: Table): string[] => t.foreign_keys.flatMap((f) => f.columns);

/** Badges shown next to a column: NN (not null, except PK), UQ (single-column unique), DF (default). */
export function flagsOf(t: Table, col: string): string[] {
  const c = t.columns.find((x) => x.name === col);
  if (!c) return [];
  const f: string[] = [];
  if (c.not_null && !pkColumns(t).includes(col)) f.push('NN');
  const unique = t.constraints.some((k) => 'Unique' in k.kind && k.kind.Unique.columns.length === 1 && k.kind.Unique.columns[0] === col);
  if (unique) f.push('UQ');
  if (c.default != null || c.generated != null) f.push('DF');
  return f;
}

/** Columns referenced by a FK: explicit, or the target's primary key when omitted (SQL default). */
export function refColumns(fkRef: string[], target?: Table): string[] {
  return fkRef.length ? fkRef : target ? pkColumns(target) : [];
}

/** Applies a core patch to the view the UI holds. */
export function applyPatch(view: ProjectView, patch: Patch, flags?: { can_undo: boolean; can_redo: boolean }): ProjectView {
  const removed = new Set(patch.removed_tables.map(qkey));
  const changed = new Map(patch.tables.map((t) => [tkey(t), t]));
  const tables = view.tables.filter((t) => !removed.has(tkey(t)) && !changed.has(tkey(t))).concat([...changed.values()]);
  tables.sort((a, b) => tkey(a).localeCompare(tkey(b)));
  const diagrams = { ...view.diagrams, ...patch.diagrams };
  for (const d of patch.removed_diagrams) delete diagrams[d];
  return { ...view, tables, diagrams, objects: patch.objects ?? view.objects, issues: patch.issues ?? view.issues, review: patch.review ?? view.review, ...(flags ?? {}) };
}

/** Error message for a new identifier, or undefined when valid. `taken` = names in the same scope, `max` = bytes a name can have. */
export function nameError(name: string, taken: string[], max: number | null = 63): string | undefined {
  if (!name.trim()) return tr('Il nome non può essere vuoto.', 'The name cannot be empty.');
  if (name !== name.trim()) return tr('Niente spazi all’inizio o alla fine.', 'No spaces at the start or at the end.');
  if (max !== null && new TextEncoder().encode(name).length > max) return tr('Massimo 63 byte in PostgreSQL.', '63 bytes at most in PostgreSQL.');
  if (taken.includes(name)) return tr('Nome già usato.', 'Name already used.');
  return undefined;
}

export function freeName(base: string, taken: Iterable<string>): string {
  const used = new Set(taken);
  if (!used.has(base)) return base;
  let n = 2;
  while (used.has(`${base}_${n}`)) n++;
  return `${base}_${n}`;
}

export const column = (name: string, data_type: string, extra: Partial<Column> = {}): Column => ({
  name, data_type, not_null: false, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [], ...extra,
});

/** The type of a new column that does not ask for another one. */
export const textType = (caps?: Capabilities): string => caps?.types.find((t) => t.toLowerCase() === 'text') ?? 'text';

/** A new table with a primary key that numbers itself, named `nuova_tabella[_N]`. */
export function newTable(view: ProjectView, schema: string, caps?: Capabilities): Table {
  const name = freeName(tr('nuova_tabella', 'new_table'), view.tables.filter((t) => t.name.schema === schema).map((t) => t.name.name));
  return {
    name: { schema, name },
    // Without an identity the key is written alone: in SQLite an INTEGER key numbers itself.
    columns: [column('id', caps?.types[0] ?? 'bigint', caps?.identity === false ? {} : { not_null: true, identity: 'ByDefault' })],
    constraints: [{ name: `${name}_pkey`, kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }],
    foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [],
  };
}

/** Schemas in use: from tables and from opaque objects. */
export function schemasOf(view: Pick<ProjectView, 'tables' | 'objects'>): string[] {
  const s = new Set<string>([defaultSchema()]);
  view.tables.forEach((t) => s.add(t.name.schema));
  view.objects.forEach((o) => o.name && o.kind !== 'extension' && s.add(o.name.schema));
  return [...s].sort();
}

/** Ops that put `table` at `pos` in diagram `path` (the main one by default). When the diagram
 * does not exist yet, it is created with every table at its `current` position, so nothing moves. */
export function placeOps(view: ProjectView, table: string, pos: { x: number; y: number }, path = MAIN_DIAGRAM, current?: Map<string, Pos>): Op[] {
  const x = Math.round(pos.x), y = Math.round(pos.y);
  const d: Diagram | undefined = view.diagrams[path];
  if (!d) return [...createOps(path, current, table), { kind: 'Diagram', op: 'AddEntities', path, entities: [{ ref: table, x, y }] }];
  if (!d.entities.some((e) => e.ref === table)) return [{ kind: 'Diagram', op: 'AddEntities', path, entities: [{ ref: table, x, y }] }];
  return [{ kind: 'Diagram', op: 'MoveEntities', path, moves: [[table, x, y]] }];
}

/** Creates diagram `path`, keeping the tables where they are shown now (`except` is placed apart). */
export function createOps(path: string, current?: Map<string, Pos>, except?: string): Op[] {
  const ops: Op[] = [{ kind: 'Diagram', op: 'CreateDiagram', path, name: path === MAIN_DIAGRAM ? tr('Tutte le tabelle', 'All tables') : tr('Diagramma', 'Diagram') }];
  const entities = [...(current ?? new Map<string, Pos>())].filter(([k]) => k !== except).map(([ref, p]) => ({ ref, x: Math.round(p.x), y: Math.round(p.y) }));
  if (entities.length) ops.push({ kind: 'Diagram', op: 'AddEntities', path, entities });
  return ops;
}

// ── Diagrams ──────────────────────────────────────────────────────────────────────────────────

export type DiagramItem = { path: string; name: string; folder: string };

/** "Tutte le tabelle" (the main diagram, saved or not) first, then the others by folder and name. */
export function diagramList(view: ProjectView): DiagramItem[] {
  const others = Object.entries(view.diagrams)
    .filter(([p]) => p !== MAIN_DIAGRAM)
    .map(([path, d]) => ({ path, name: d!.diagram, folder: path.slice('diagrams/'.length).split('/').slice(0, -1).join('/') }))
    .sort((a, b) => a.folder.localeCompare(b.folder) || a.name.localeCompare(b.name));
  return [{ path: MAIN_DIAGRAM, name: tr('Tutte le tabelle', 'All tables'), folder: '' }, ...others];
}

/** Tables a diagram shows: every table on the main one, its entities elsewhere. */
export function tablesOf(view: ProjectView, path: string): Table[] {
  if (path === MAIN_DIAGRAM) return view.tables;
  const refs = new Set((view.diagrams[path]?.entities ?? []).map((e) => e.ref));
  return view.tables.filter((t) => refs.has(tkey(t)));
}

/** Keys of the tables with an error: about them or one of their parts, or in their file. */
export function tablesWithErrors(tables: Table[], issues: Issue[]): Set<string> {
  const errors = issues.filter((i) => i.severity === 'Error');
  return new Set(tables.filter((t) => {
    const key = tkey(t), file = `schema/${t.name.schema}/${t.name.name}.sql`;
    return errors.some((i) => i.file === file || i.object === key || i.object?.startsWith(`${key}.`));
  }).map(tkey));
}

/** The folders diagrams already live in (`erp`, `shipments`…), sorted. */
export const diagramFolders = (view: ProjectView): string[] => [...new Set(diagramList(view).map((d) => d.folder).filter(Boolean))].sort();

/** The path of diagram `path` once moved to `folder` ('' = the root): same file name. */
export const movedPath = (path: string, folder: string): string => `diagrams/${folder ? `${folder}/` : ''}${path.split('/').pop()}`;

/** A free file name for a new diagram: `diagrams/<folder>/<slug>.yaml`. */
export function newDiagramPath(view: ProjectView, name: string, folder = ''): string {
  const slug = name.toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '') || 'diagramma';
  const taken = new Set(Object.keys(view.diagrams).map((p) => p.toLowerCase()));
  const dir = folder ? `diagrams/${folder}/` : 'diagrams/';
  let path = `${dir}${slug}.yaml`;
  for (let n = 2; taken.has(path.toLowerCase()); n++) path = `${dir}${slug}-${n}.yaml`;
  return path;
}

/** Columns an entity shows: its own list, else by the diagram's mode (keys: PK and FK columns). */
export function visibleColumns(t: Table, entity: Entity | undefined, show: Show): string[] {
  const all = t.columns.map((c) => c.name);
  if (entity?.columns) return all.filter((c) => entity.columns!.includes(c));
  if (show === 'names') return [];
  if (show === 'keys') {
    const keys = new Set([...pkColumns(t), ...fkColumns(t)]);
    return all.filter((c) => keys.has(c));
  }
  return all;
}

/** The box around an area's tables, with room for its label. */
export function areaBox(area: Area, layout: Map<string, Pos>, size: (key: string) => { w: number; h: number } | undefined): { x: number; y: number; w: number; h: number } | undefined {
  const boxes = area.tables.flatMap((k) => {
    const p = layout.get(k), s = size(k);
    return p && s ? [{ ...p, ...s }] : [];
  });
  if (!boxes.length) return undefined;
  const PAD = 24, LABEL = 28;
  const x = Math.min(...boxes.map((b) => b.x)) - PAD, y = Math.min(...boxes.map((b) => b.y)) - PAD - LABEL;
  return { x, y, w: Math.max(...boxes.map((b) => b.x + b.w)) + PAD - x, h: Math.max(...boxes.map((b) => b.y + b.h)) + PAD - y };
}

// ── Layout ────────────────────────────────────────────────────────────────────────────────────

export type Pos = { x: number; y: number };
const CH = 7.2; // IBM Plex Mono 12px advance width
const GAP = 40;

/** Size of a table node; `shown` limits the rows (all columns by default). */
export function nodeSize(t: Table, shown?: string[]): { w: number; h: number } {
  const cols = shown ? t.columns.filter((c) => shown.includes(c.name)) : t.columns;
  const row = Math.max(0, ...cols.map((c) => (c.name.length + Math.min(c.data_type.length, 18)) * CH + flagsOf(t, c.name).length * 17));
  return { w: Math.max(200, Math.ceil(row + 56), Math.ceil(t.name.name.length * 7.4 + 60)), h: 35 + cols.length * 24 };
}

/** The tables with a relation to another one of `tables`. */
export function relatedTables(tables: Table[]): Set<string> {
  const keys = new Set(tables.map(tkey)), out = new Set<string>();
  for (const t of tables) for (const f of t.foreign_keys) {
    const from = tkey(t), to = qkey(f.ref_table);
    if (to !== from && keys.has(to)) out.add(from).add(to);
  }
  return out;
}

/** Auto-layout (dagre): referenced tables on the left, their children to the right; tables
 * without relations follow in a grid. `shown` gives the rows each table displays. */
export function autoLayout(tables: Table[], shown?: (t: Table) => string[] | undefined): Map<string, Pos> {
  const g = new dagre.graphlib.Graph();
  g.setGraph({ rankdir: 'LR', nodesep: GAP, ranksep: 120, marginx: 20, marginy: 40 });
  g.setDefaultEdgeLabel(() => ({}));
  const related = relatedTables(tables);
  for (const t of tables) {
    if (!related.has(tkey(t))) continue;
    const s = nodeSize(t, shown?.(t));
    g.setNode(tkey(t), { width: s.w, height: s.h });
  }
  for (const t of tables) {
    for (const f of t.foreign_keys) {
      const to = qkey(f.ref_table);
      if (to !== tkey(t) && related.has(to)) g.setEdge(to, tkey(t));
    }
  }
  dagre.layout(g);
  const out = new Map<string, Pos>();
  let right = 0, bottom = 0;
  for (const k of related) {
    const n = g.node(k);
    out.set(k, { x: Math.round(n.x - n.width / 2), y: Math.round(n.y - n.height / 2) });
    right = Math.max(right, n.x + n.width / 2);
    bottom = Math.max(bottom, n.y + n.height / 2);
  }
  // The others: columns as tall as the tables above, or enough of them for a grid wider than tall.
  const loose = tables.filter((t) => !related.has(tkey(t))).map((t) => ({ key: tkey(t), ...nodeSize(t, shown?.(t)) }));
  const area = loose.reduce((sum, s) => sum + (s.w + GAP) * (s.h + GAP), 0);
  const height = Math.max(bottom, Math.sqrt(area / 1.6));
  let x = related.size ? Math.round(right) + 120 : 20, y = 40, w = 0;
  for (const s of loose) {
    if (y > 40 && y + s.h > height) { x += w + GAP; y = 40; w = 0; }
    out.set(s.key, { x, y });
    y += s.h + GAP;
    w = Math.max(w, s.w);
  }
  return out;
}

/** The last auto-layout, reused while the same tables (with the same number of columns) need one:
 * edits that do not change a node's size do not move the tables around, nor cost a re-layout. */
let lastLayout: { key: string; pos: Map<string, Pos> } | undefined;
export function cachedAutoLayout(tables: Table[]): Map<string, Pos> {
  const key = tables.map((t) => { const s = nodeSize(t); return `${tkey(t)}\u0000${s.w}x${s.h}`; }).join('\u0001');
  if (lastLayout?.key !== key) lastLayout = { key, pos: autoLayout(tables) };
  return lastLayout.pos;
}

/** Positions for every table: saved entities first, auto-layout for the rest (placed to the right). */
export function layoutOf(tables: Table[], entities: Entity[]): Map<string, Pos> {
  const saved = new Map(entities.map((e) => [e.ref, { x: e.x, y: e.y }]));
  const missing = tables.filter((t) => !saved.has(tkey(t)));
  const maxX = Math.max(0, ...tables.filter((t) => saved.has(tkey(t))).map((t) => saved.get(tkey(t))!.x + nodeSize(t).w));
  const auto = cachedAutoLayout(missing);
  const out = new Map(saved);
  for (const [k, p] of auto) out.set(k, { x: p.x + (saved.size ? maxX + 80 : 0), y: p.y });
  return out;
}

/** First spot near `want` where a node of `size` does not overlap the placed ones. */
export function freeSpot(placed: { x: number; y: number; w: number; h: number }[], size: { w: number; h: number }, want: Pos): Pos {
  const hits = (x: number, y: number) => placed.some((p) => x < p.x + p.w + GAP && p.x < x + size.w + GAP && y < p.y + p.h + GAP && p.y < y + size.h + GAP);
  for (let ring = 0; ring < 40; ring++) {
    for (const [dx, dy] of [[0, 0], [1, 0], [0, 1], [-1, 0], [0, -1], [1, 1], [-1, 1]]) {
      const x = Math.max(20, want.x + dx * ring * 60), y = Math.max(40, want.y + dy * ring * 60);
      if (!hits(x, y)) return { x, y };
    }
  }
  return want;
}

/** One batch that puts every table at `positions` on diagram `path` (one undo step). */
export function layoutOps(view: ProjectView, path: string, positions: Map<string, Pos>): Op[] {
  const d = view.diagrams[path];
  const have = new Set((d?.entities ?? []).map((e) => e.ref));
  const ops: Op[] = d ? [] : createOps(path);
  const moves: [string, number, number][] = [], add: Entity[] = [];
  positions.forEach((p, k) => (have.has(k) ? moves.push([k, Math.round(p.x), Math.round(p.y)]) : add.push({ ref: k, x: Math.round(p.x), y: Math.round(p.y) })));
  if (add.length) ops.push({ kind: 'Diagram', op: 'AddEntities', path, entities: add });
  if (moves.length) ops.push({ kind: 'Diagram', op: 'MoveEntities', path, moves });
  return ops;
}

export type Hit = { table: string; column?: string; label: string };

/** Quick search: table names first (prefix before substring), then columns; at most `limit`. */
export function searchTables(tables: Table[], q: string, limit = 20): Hit[] {
  const s = q.trim().toLowerCase();
  if (!s) return [];
  const score = (name: string) => (name.toLowerCase().startsWith(s) ? 0 : name.toLowerCase().includes(s) ? 1 : -1);
  const hits: (Hit & { rank: number })[] = [];
  for (const t of tables) {
    const r = score(t.name.name);
    if (r >= 0) hits.push({ table: tkey(t), label: shown(tkey(t)), rank: r });
    for (const c of t.columns) {
      const rc = score(c.name);
      if (rc >= 0) hits.push({ table: tkey(t), column: c.name, label: `${shown(tkey(t))}.${c.name}`, rank: 2 + rc });
    }
  }
  return hits.sort((a, b) => a.rank - b.rank || a.label.localeCompare(b.label)).slice(0, limit).map((h) => ({ table: h.table, column: h.column, label: h.label }));
}

/** A folder of diagrams: `a/b` with letters, digits and `- _ . %` in each part; empty = none. */
export const folderError = (f: string): string | undefined => (f === '' || f.split('/').every((p) => /^[A-Za-z0-9._%-]+$/.test(p) && p !== '.' && p !== '..') ? undefined : tr('Cartella non valida: usa lettere, numeri, - _ . e / tra le parti.', 'Invalid folder: use letters, digits, - _ . and / between the parts.'));
