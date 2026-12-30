// Dev-only IPC mock for the Playwright E2E tests (e2e/*.spec.ts). Loaded by main.tsx only when the
// test sets `window.__OPEN_SCHEMA_E2E__`; never part of a production build path.
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import type { ApplyResult, Datasource, DialectInfo, Plan, PlanOptions, Step, SyncChoice, Conversion, DbsImport, Diagram, DiagramOp, ImportApplied, Op, ProjectView, ReviewItem, Table, Usage, CommitDraft, GitInfo, PullOutcome, PushOutcome, RefInfo } from '../api/bindings';
import { POSTGRES } from './dialects';
import type { AgentsStatus, ApplyView, Outcome, CloneScan, CompareView, DatasourcesView, FileChange, SchemaView, TestReport } from '../api/core';

export interface E2EState {
  view: ProjectView;
  /** The databases a Project can be for (default: PostgreSQL alone). */
  dialects?: DialectInfo[];
  calls: { cmd: string; args: unknown }[];
  update?: { version: string; notes: Record<string, string> };
  updateError?: string;
  installError?: string;
  pick?: string | null;
  failNext?: string;
  /** Milliseconds the mocked project_open/project_create take, and an error they fail with. */
  openDelay?: number;
  openError?: string;
  /** Draw minimize / maximize / close, as in the desktop window (the top bar is measured with them). */
  windowControls?: boolean;
  /** The window is in full screen (read again on every resize). */
  fullscreen?: boolean;
  /** A shell of the terminal panel ends at its first command. */
  shellExits?: boolean;
  imported?: DbsImport;
  conversion?: Conversion;
  skipped?: string[];
  usages?: Usage[];
  agents?: AgentsStatus;
  preview?: FileChange[];
  /** Datasources (milestone 5): what ds_list returns, the compare result, the steps of the plan by item. */
  ds?: DatasourcesView;
  test?: TestReport | string;
  compare?: CompareView | string;
  /** What `git_probe` returns (default: a Project at the top), or the error it fails with. */
  probe?: { project: boolean; projects: string[]; dbs: number };
  probeError?: string;
  /** What `clone_scan` returns (default: the cloned folder is a Project). */
  cloneScan?: CloneScan;
  /** What `ds_create_file` answers: a path, null = cancelled, `!…` = an error. */
  createFile?: string | null;
  /** What `schemas_list` returns (default: the schemas of `compare`). */
  schemas?: SchemaView[];
  steps?: Step[];
  /** The plan and its script by selected items, sorted and separated by spaces: in place of `steps`. */
  plans?: Record<string, { plan: Plan; script: string }>;
  /** Errors `apply_run` fails with before it changes anything, one for each time. */
  refusals?: string[];
  /** Milliseconds `plan_build` takes, and an error it fails with. */
  planDelay?: number;
  planError?: string;
  /** Id of the step that fails when Applica runs (the others before it succeed). */
  failAt?: string;
  /** Something that fails after Applica has changed the database. */
  applyWarning?: string;
  /** What the outcome of Apply has in place of the usual one. */
  outcome?: Partial<Outcome>;
  /** Git as the window sees it; absent = Git not installed. Outcomes are consumed in order. */
  git?: { info: GitInfo; pulls?: PullOutcome[]; pushes?: PushOutcome[]; draft?: CommitDraft; refs?: RefInfo[]; diff?: ReviewItem[] };
}

const empty = (): ApplyResult['patch'] => ({ tables: [], removed_tables: [], objects: null, issues: null, diagrams: {}, removed_diagrams: [], review: null });

/** Just enough of the core's diagram operations for the UI flows under test. */
function applyDiagram(diagrams: Record<string, Diagram>, o: DiagramOp, patch: ApplyResult['patch']) {
  const d = diagrams[o.path];
  const touch = (path: string) => { patch.diagrams[path] = structuredClone(diagrams[path]); };
  switch (o.op) {
    case 'CreateDiagram': diagrams[o.path] = { diagram: o.name, show: 'columns', entities: [], areas: [], notes: [] }; break;
    case 'RenameDiagram': {
      d.diagram = o.name;
      if (o.new_path && o.new_path !== o.path) {
        if (Object.keys(diagrams).some((k) => k.toLowerCase() === o.new_path!.toLowerCase())) throw `Il diagramma ${o.new_path} esiste già`;
        diagrams[o.new_path] = d;
        delete diagrams[o.path];
        patch.removed_diagrams.push(o.path);
        touch(o.new_path);
        return;
      }
      break;
    }
    case 'DeleteDiagram': delete diagrams[o.path]; patch.removed_diagrams.push(o.path); return;
    case 'AddEntities': d.entities.push(...o.entities); break;
    case 'RemoveEntities': d.entities = d.entities.filter((e) => !o.tables.includes(e.ref)); break;
    case 'SetEntityColumns': d.entities.find((e) => e.ref === o.table)!.columns = o.columns; break;
    case 'MoveEntities': o.moves.forEach(([t, x, y]) => { const e = d.entities.find((e) => e.ref === t)!; e.x = x; e.y = y; }); break;
    case 'SetShow': d.show = o.show; break;
    case 'AddArea': d.areas.push(o.area); break;
    case 'UpdateArea': d.areas = d.areas.map((a) => (a.name === o.name ? o.area : a)); break;
    case 'RemoveArea': d.areas = d.areas.filter((a) => a.name !== o.name); break;
    case 'AddNote': d.notes.push(o.note); break;
    case 'UpdateNote': d.notes[o.index] = o.note; break;
    case 'RemoveNote': d.notes.splice(o.index, 1); break;
    default: break;
  }
  touch(o.path);
}

export function installMock() {
  const state = (window as unknown as { __OPEN_SCHEMA_E2E__: E2EState }).__OPEN_SCHEMA_E2E__;
  state.view.dialect ??= 'postgres';
  let review: ReviewItem[] = structuredClone(state.view.review ?? []);
  let terms = 0;
  const shells = new Map<number, { onmessage?: (e: unknown) => void } | undefined>();
  // Tables as the core would hold them: the model operations the canvas sends are applied here.
  let tables: Table[] = structuredClone(state.view.tables);
  const diagrams: Record<string, Diagram> = structuredClone(state.view.diagrams ?? {}) as Record<string, Diagram>;
  const ds: DatasourcesView | undefined = state.ds && structuredClone(state.ds);
  let planned: Plan = { steps: [], excluded: [], verifications: [], rebuilds: [], checks: [], backup: false };
  let token = 0;
  const gitInfo = () => state.git?.info ?? { installed: false, repo: false, user_name: null, user_email: null, configured: false, branch: null, upstream: null, ahead: 0, behind: 0, remotes: [], changed: [], conflicts: [], merging: false, stash: false } satisfies GitInfo;
  mockWindows('main');
  mockIPC((cmd, args) => {
    if (cmd.startsWith('plugin:event|')) return 1;
    state.calls.push({ cmd, args });
    if (state.failNext && cmd.startsWith('model_')) {
      const msg = state.failNext;
      state.failNext = undefined;
      throw msg;
    }
    switch (cmd) {
      case 'plugin:app|version': return '0.1.5';
      case 'update_check': if (state.updateError) throw state.updateError; return state.update ?? null;
      case 'update_install': {
        const ch = (args as { onProgress: { onmessage: (p: unknown) => void } }).onProgress;
        ch.onmessage({ done: 5_000_000, total: 10_000_000, installing: false });
        if (state.installError) return new Promise((_, fail) => setTimeout(() => fail(state.installError), 300));
        return new Promise(() => {}); // the app restarts
      }
      case 'plugin:dialog|open': return state.pick === undefined ? '/tmp/progetto' : state.pick;
      case 'export_diagram': { const a = args as { pngBase64: string | null; pdfBase64: string | null }; return `/tmp/export.${a.pngBase64 ? 'png' : a.pdfBase64 ? 'pdf' : 'svg'}`; }
      case 'diagram_html_export': return '/tmp/export.html';
      case 'object_usages': return state.usages ?? [];
      case 'agents_status': return state.agents ?? { agents: [], command: null };
      case 'agents_preview': return state.preview ?? [];
      case 'agents_apply': return (args as { preview: FileChange[] }).preview.filter((c) => !c.error).map((c) => c.path);
      case 'command_install': return '/home/u/.local/bin/open-schema';
      case 'term_open': {
        // The channel is a Tauri Channel object: greet through it like a shell prompt.
        const ch = (args as { onEvent?: { onmessage?: (e: unknown) => void } }).onEvent;
        setTimeout(() => ch?.onmessage?.({ kind: 'data', data: 'mock$ ' }), 0);
        shells.set(++terms, ch);
        return terms;
      }
      case 'term_write': {
        const { id, data } = args as { id: number; data: string };
        if (state.shellExits && data.includes('\r')) setTimeout(() => shells.get(id)?.onmessage?.({ kind: 'exit' }), 0); // the first command ends the shell
        return null;
      }
      case 'term_resize': case 'term_close': return null;
      case 'plugin:window|is_maximized': return false;
      case 'plugin:window|is_fullscreen': return !!state.fullscreen;
      case 'plugin:window|minimize': case 'plugin:window|toggle_maximize': case 'plugin:window|close': case 'plugin:window|start_dragging': return null;
      case 'dialects': return state.dialects ?? [POSTGRES];
      case 'project_open': case 'project_create':
        if (state.openError || state.openDelay) return new Promise((ok, fail) => setTimeout(() => (state.openError ? fail(state.openError) : ok(state.view)), state.openDelay ?? 0));
        return state.view;
      case 'git_probe': if (state.probeError) throw state.probeError; return state.probe ?? { project: true, projects: [], dbs: 0 };
      case 'clone_scan': return state.cloneScan ?? { project: (args as { path: string }).path, dbs: [], projects: [] };
      case 'import_dbs': if (!state.imported) throw 'import non previsto'; return state.imported;
      case 'import_convert': if (!state.conversion) throw 'conversione non prevista'; return state.conversion;
      case 'import_apply': {
        const created = (state.conversion?.tables ?? []).filter((t) => !state.view.tables.some((x) => x.name.schema === t.name.schema && x.name.name === t.name.name));
        return { result: { patch: { ...empty(), tables: created }, can_undo: true, can_redo: false }, skipped: state.skipped ?? [] } satisfies ImportApplied;
      }
      case 'docs_export': return '/tmp/documentazione.html';
      case 'git_info': return structuredClone(gitInfo());
      case 'git_fetch': case 'git_init': case 'git_clone': return null;
      case 'git_pull': return state.git?.pulls?.shift() ?? { kind: 'UpToDate' };
      case 'git_push': return state.git?.pushes?.shift() ?? { kind: 'Pushed' };
      case 'git_stash_apply': { const i = gitInfo(); i.stash = false; return { kind: 'Merged' } satisfies PullOutcome; }
      case 'git_draft': return state.git?.draft ?? { message: 'Update schema model', assisted_by: [] };
      case 'git_commit': { gitInfo().changed = []; return 'abc1234'; }
      case 'git_resolve': { const i = gitInfo(); i.conflicts = i.conflicts.filter((c) => c.path !== (args as { path: string }).path); return null; }
      case 'git_resolve_tool': return null;
      case 'git_finish_merge': { gitInfo().merging = false; return null; }
      case 'git_abort_merge': { const i = gitInfo(); i.merging = false; i.conflicts = []; return null; }
      case 'git_refs': return state.git?.refs ?? [];
      case 'git_diff': return state.git?.diff ?? [];
      case 'project_view': return structuredClone(state.view);
      case 'set_language': return null;
      case 'project_close': return null;
      case 'ddl_full': return 'SET check_function_bodies = false;\n\nCREATE TABLE public.customer (\n  id bigint\n);\n';
      case 'model_apply': {
        // Echo what the UI needs to follow: created, renamed and dropped tables.
        const patch = empty();
        for (const o of (args as { ops: Op[] }).ops) {
          if (o.kind === 'Diagram') { applyDiagram(diagrams, o, patch); continue; }
          if (o.kind === 'Review') {
            const done = new Set(o.targets.map((t) => JSON.stringify(t)));
            review = review.filter((i) => !done.has(JSON.stringify(i.target)));
            patch.review = review;
            continue;
          }
          const same = (q: { schema: string; name: string }) => (x: Table) => x.name.schema === q.schema && x.name.name === q.name;
          if (o.op === 'CreateTable') { tables.push(structuredClone(o.table)); patch.tables.push(o.table); continue; }
          if (o.op === 'DropTable') { tables = tables.filter((x) => !same(o.table)(x)); patch.removed_tables.push(o.table); continue; }
          if (o.op === 'RenameTable') {
            const t = tables.find(same(o.table));
            if (t) { tables = tables.filter((x) => x !== t); const n = { ...t, name: o.new_name }; tables.push(n); patch.removed_tables.push(o.table); patch.tables.push(n); }
            continue;
          }
          const t = 'table' in o ? tables.find(same(o.table as Table['name'])) : undefined;
          if (!t) continue;
          if (o.op === 'AddColumn') t.columns.push(o.column);
          else if (o.op === 'AddForeignKey') t.foreign_keys.push(o.foreign_key);
          else if (o.op === 'DropForeignKey') t.foreign_keys = t.foreign_keys.filter((f) => f.name !== o.name);
          else if (o.op === 'AddConstraint') t.constraints.push(o.constraint);
          else if (o.op === 'DropConstraint') t.constraints = t.constraints.filter((c) => c.name !== o.name);
          else continue;
          patch.tables = patch.tables.filter((x) => !same(t.name)(x)).concat(structuredClone(t));
        }
        return { patch, can_undo: true, can_redo: false } satisfies ApplyResult;
      }
      case 'model_undo': return { patch: empty(), can_undo: false, can_redo: true } satisfies ApplyResult;
      case 'model_redo': return { patch: empty(), can_undo: true, can_redo: false } satisfies ApplyResult;
      case 'ds_list': return ds ?? { datasources: [], environments: [], protected: {}, baselines: {}, path: '/home/u/.config/open-schema/datasources.yaml' };
      case 'ds_save': {
        const { ds: d, previous } = args as { ds: Datasource; previous: string | null };
        if (!d.host && !d.path) throw d.dialect === 'sqlite' ? 'Datasource: path mancante' : 'Datasource: host mancante';
        const all = ds!.datasources;
        const i = all.findIndex((x) => x.id === (previous ?? d.id));
        if (i >= 0) all[i] = { ...d, keyring: all[i].keyring }; else all.push(d);
        return ds;
      }
      case 'ds_delete': {
        const { id } = args as { id: string };
        ds!.datasources = ds!.datasources.filter((d) => d.id !== id);
        ds!.environments.forEach((e) => { if (e.datasource === id) e.datasource = null; });
        return ds;
      }
      case 'ds_password': {
        const { id, password } = args as { id: string; password: string | null };
        ds!.datasources.find((d) => d.id === id)!.keyring = !!password;
        return ds;
      }
      case 'ds_create_file': if (state.createFile === undefined) throw 'creazione non prevista'; if (state.createFile?.startsWith('!')) throw state.createFile.slice(1); return state.createFile;
      case 'ds_test': if (typeof state.test === 'string') throw state.test; return state.test;
      case 'envs_save': {
        const { envs } = args as { envs: (DatasourcesView['environments'][number] & { previous: string | null })[] };
        ds!.environments = envs.map((e) => ({ name: e.name, color: e.color, protected: e.protected, datasource: e.datasource }));
        return ds;
      }
      case 'target_set': {
        const { env, id } = args as { env: string; id: string | null };
        ds!.environments.forEach((e) => { if (id && e.datasource === id) e.datasource = null; }); // one environment per datasource
        ds!.environments.find((e) => e.name === env)!.datasource = id;
        return ds;
      }
      case 'table_read': {
        const a = args as { schema: string; name: string; filter: string; limit: number };
        if (a.filter.includes('boom')) throw 'column "boom" does not exist';
        const all = [['1', 'open'], ['2', 'closed'], ['3', null], ['4', 'open'], ['5', 'open'], ['6', 'open'], ['7', 'closed']];
        const rows = all.filter((r) => !a.filter || (a.filter.includes('open') ? r[1] === 'open' : true)).slice(0, a.limit);
        return { columns: ['id', 'status'], rows };
      }
      case 'schemas_list': {
        if (typeof state.compare === 'string') throw state.compare;
        const names = [...new Set((state.compare?.changes ?? []).map((c) => c.key.name.schema))].sort();
        return state.schemas ?? names.map((name) => ({ name, db_tables: 1, project_tables: 1 }));
      }
      case 'compare_run': {
        if (typeof state.compare === 'string') throw state.compare;
        const only = (args as { schemas: string[] }).schemas;
        return only.length ? { ...state.compare!, changes: state.compare!.changes.filter((c) => only.includes(c.key.name.schema)) } : state.compare;
      }
      case 'sync_import': return { patch: { ...empty(), tables: (args as { choice: SyncChoice }).choice.import.length ? [state.view.tables[0]] : [] }, can_undo: true, can_redo: false } satisfies ApplyResult;
      case 'plan_build': {
        if (state.planError) throw state.planError;
        const { selected, options } = args as { selected: string[]; options: PlanOptions };
        if (state.plans) {
          const c = state.compare as CompareView;
          const real = state.plans[[...selected].sort().join(' ')] ?? { plan: { steps: [], excluded: [], verifications: [], rebuilds: [], checks: [], backup: false }, script: '' };
          planned = { ...real.plan, backup: real.plan.backup && options.backup };
          return { token: ++token, plan: planned, script: real.script, database: c.database, protected: c.protected, read_only: c.read_only };
        }
        const steps = (state.steps ?? []).filter((x) => x.item && selected.includes(x.item));
        planned = { steps, excluded: [], verifications: [], rebuilds: [], checks: [], backup: false };
        const body = steps.map((x) => `${x.note ? `\n-- ${x.destructive ? 'DISTRUTTIVA: ' : ''}${x.note}` : ''}\n${x.sql}\n`).join('');
        const c = state.compare as CompareView;
        const built = { token: ++token, plan: planned, script: `-- progetto → ${c.database}\nBEGIN;\n${body}\nCOMMIT;\n`, database: c.database, protected: c.protected, read_only: c.read_only };
        return state.planDelay ? new Promise((ok) => setTimeout(() => ok(built), state.planDelay)) : built;
      }
      case 'apply_run': {
        const c = state.compare as CompareView, a = args as { token: number; confirm: string | null; destructive: boolean };
        if (a.token !== token) throw 'Il piano è cambiato: controllalo di nuovo prima di eseguire';
        const refusal = state.refusals?.shift();
        if (refusal) { token++; throw refusal; } // the plan is used up
        if (planned.steps.some((x) => x.destructive) && !a.destructive) throw 'Il piano contiene operazioni distruttive non confermate';
        if (c.protected && a.confirm !== c.database) throw 'Ambiente protetto: digita il nome del database per confermare';
        const failed = planned.steps.findIndex((x) => x.item === state.failAt);
        const steps = planned.steps.map((x, i) => ({ sql: x.sql, item: x.item, phase: x.phase, ms: 3 + i, rows: i === 0 ? 12408 : null, notices: i === 0 ? ['NOTICE: tabella riscritta'] : [],
          status: failed < 0 ? 'Ok' as const : i < failed ? 'RolledBack' as const : i === failed ? 'Failed' as const : 'Skipped' as const, error: i === failed ? 'ERRORE: valore troppo lungo' : null }));
        return { outcome: { steps, verifications: [], backup: null, ok: failed < 0, ms: 1840, warning: state.applyWarning ?? null, ...state.outcome }, log: 'log dell’esecuzione' } satisfies ApplyView;
      }
      case 'save_text': return `/tmp/${(args as { name: string }).name}`;
      default: throw `comando non simulato: ${cmd}`;
    }
  }, { shouldMockEvents: true });
}
