// Typed wrappers around the Tauri commands of src-tauri/src/lib.rs. All model logic lives in the
// Rust core; the UI only sends operations and applies the returned patches.
import { Channel, invoke } from '@tauri-apps/api/core';
import { getVersion } from '@tauri-apps/api/app';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import type { Lang } from '../lib/lang';
import type { ApplyResult, BaselineMeta, CompareChange, Conversion, Datasource, Dialect, DialectInfo, Phase, Plan, PlanOptions, SyncChoice, DbsImport, ImportApplied, NameStyle, Op, Placement, ProjectView, QName, Resolution, SourceDialect, Usage, CommitDraft, GitInfo, PullOutcome, PushOutcome, RefInfo, ReviewItem, Side } from './bindings';

/** A coding agent in the "Collega" dialog (crates/cli/src/setup.rs). */
/** `prompt_arg` null = the agent cannot start with a prompt (no "Analizza"). */
export interface AgentRow { id: string; name: string; bin: string; launch: string; file: string; steps: string; prompt_arg: string | null; found: boolean; linked: boolean }
export interface AgentsStatus { agents: AgentRow[]; command: string | null }
/** One file "Collega"/"Scollega" would write: `after` null = deleted, `error` = left untouched. */
export interface FileChange { path: string; before: string | null; after: string | null; error: string | null }
/** The view structs of src-tauri/src/datasource.rs and the pg crate (not generated). */
export interface EnvView { name: string; color: string | null; protected: boolean; datasource: string | null }
/** An environment as edited: `previous` is its name before, null for a new one. */
export interface EnvEdit extends EnvView { previous: string | null }
export interface DatasourcesView { datasources: Datasource[]; environments: EnvView[]; protected: Record<string, boolean>; baselines: Record<string, BaselineMeta>; path: string }
export interface TestReport { version: string; latency_ms: number; database: string; user: string; superuser: boolean; can_create: boolean; read_only: boolean; ssl: boolean; warnings?: string[] }
export interface CompareView {
  id: string; name: string; env: string | null; protected: boolean; read_only: boolean; database: string; version: string; ms: number; first: boolean; synced_at: string | null;
  changes: CompareChange[]; ignored: number; unnamed: number; warnings: string[]; uncommitted: string[];
  /** Of a database in a file: where it is, its size in bytes, how many of the tables that differ have `--` comments. */
  path?: string | null; size?: number | null; commented?: number;
}
/** A schema Sync can read: tables in the database and in the Project. */
/** Rows of a table, every value as text (`null` = NULL). */
export interface RowsView { columns: string[]; rows: (string | null)[][] }
export interface SchemaView { name: string; db_tables: number; project_tables: number }
/** `scan_clone` (not generated): the Project of a cloned folder, or else its `.dbs` files (absolute paths). */
/** `git_probe` (not generated): what a remote repository holds. */
export interface RemoteScan { project: boolean; projects: string[]; dbs: number }
export interface CloneScan { project: string | null; dbs: string[]; projects: string[] }
export interface PlanView { token: number; plan: Plan; script: string; database: string; protected: boolean; read_only: boolean }
export type Status = 'Ok' | 'Failed' | 'Skipped' | 'RolledBack';
export interface StepOutcome { sql: string; item: string | null; phase: Phase; status: Status; ms: number; rows: number | null; error: string | null; notices: string[] }
/** A check between the last statement and the commit; `error`: what is wrong. */
export interface VerificationOutcome { what: string; status: Status; ms: number; error: string | null }
/** `warning`: what failed after the database had already changed; `backup`: where the copy made first is. */
export interface Outcome { steps: StepOutcome[]; verifications: VerificationOutcome[]; backup: string | null; ok: boolean; ms: number; warning: string | null }
export interface ApplyView { outcome: Outcome; log: string }
/** src-tauri/src/update.rs (not generated). */
export interface UpdateInfo { version: string; /** What is new, by language code. */ notes: Record<string, string> }
export interface UpdateProgress { done: number; total: number | null; installing: boolean }
export type TermEvent = { kind: 'data'; data: string } | { kind: 'exit' };

export const core = {
  open: (path: string) => invoke<ProjectView>('project_open', { path }),
  create: (path: string, name: string, dialect: Dialect) => invoke<ProjectView>('project_create', { path, name, dialect }),
  /** The databases a new Project can be for, the default one first. */
  dialects: () => invoke<DialectInfo[]>('dialects'),
  importDbs: (file: string, path: string) => invoke<DbsImport>('import_dbs', { file, path }),
  convert: (sql: string, dialect: SourceDialect | null, schema: string, style: NameStyle) => invoke<Conversion>('import_convert', { sql, dialect, schema, style }),
  importApply: (sql: string, resolutions: Record<string, Resolution>, placement: Placement | null) => invoke<ImportApplied>('import_apply', { sql, resolutions, placement }),
  close: () => invoke<void>('project_close'),
  version: () => getVersion(),
  /** The newer version of the app, or null. */
  updateCheck: () => invoke<UpdateInfo | null>('update_check'),
  /** Downloads, saves the Project, installs and restarts the app. */
  updateInstall: (onProgress: (p: UpdateProgress) => void) => {
    const ch = new Channel<UpdateProgress>();
    ch.onmessage = onProgress;
    return invoke<void>('update_install', { onProgress: ch });
  },
  view: () => invoke<ProjectView | null>('project_view'),
  apply: (ops: Op[], key?: string) => invoke<ApplyResult>('model_apply', { ops, key: key ?? null }),
  undo: () => invoke<ApplyResult>('model_undo'),
  redo: () => invoke<ApplyResult>('model_redo'),
  /** The language of what the core says (errors, problems, plans). */
  setLanguage: (lang: Lang) => invoke<void>('set_language', { lang }),
  ddl: () => invoke<string>('ddl_full'),
  tableSql: (table: QName) => invoke<string>('table_sql', { table }),
  usages: (table: QName, column: string | null) => invoke<Usage[]>('object_usages', { table, column }),
  agentsStatus: () => invoke<AgentsStatus>('agents_status'),
  agentsPreview: (ids: string[], unlink: boolean) => invoke<FileChange[]>('agents_preview', { ids, unlink }),
  agentsApply: (ids: string[], unlink: boolean, preview: FileChange[]) => invoke<string[]>('agents_apply', { ids, unlink, preview }),
  commandInstall: () => invoke<string>('command_install'),
  dsList: () => invoke<DatasourcesView>('ds_list'),
  dsSave: (ds: Datasource, previous: string | null) => invoke<DatasourcesView>('ds_save', { ds, previous }),
  dsDelete: (id: string) => invoke<DatasourcesView>('ds_delete', { id }),
  dsPassword: (id: string, password: string | null) => invoke<DatasourcesView>('ds_password', { id, password }),
  dsTest: (ds: Datasource, password: string | null) => invoke<TestReport>('ds_test', { ds, password }),
  /** Asks where to put a new database in a file and makes it, empty; null if cancelled. */
  dsCreateFile: () => invoke<string | null>('ds_create_file'),
  envsSave: (envs: EnvEdit[]) => invoke<DatasourcesView>('envs_save', { envs }),
  targetSet: (env: string, id: string | null) => invoke<DatasourcesView>('target_set', { env, id }),
  tableRead: (id: string, schema: string, name: string, filter: string, limit: number) => invoke<RowsView>('table_read', { id, schema, name, filter, limit }),
  schemas: (id: string) => invoke<SchemaView[]>('schemas_list', { id }),
  /** `schemas`: the ones to read ([] = all). */
  compare: (id: string, schemas: string[]) => invoke<CompareView>('compare_run', { id, schemas }),
  syncImport: (choice: SyncChoice, ignore: string[]) => invoke<ApplyResult>('sync_import', { choice, ignore }),
  planBuild: (selected: string[], options: PlanOptions) => invoke<PlanView>('plan_build', { selected, options }),
  applyRun: (token: number, confirm: string | null, destructive: boolean) => invoke<ApplyView>('apply_run', { token, confirm, destructive }),
  /** Asks where to save (dialog shown by the core); resolves to the path, or null if cancelled. */
  saveText: (name: string, content: string) => invoke<string | null>('save_text', { name, content }),
  /** `analyze`: start `launch` with the "Analizza" prompt for these tables ([] = whole Project). */
  termOpen: (cols: number, rows: number, launch: string | null, onEvent: (e: TermEvent) => void, analyze?: string[]) => {
    const ch = new Channel<TermEvent>();
    ch.onmessage = onEvent;
    return invoke<number>('term_open', { cols, rows, launch, analyze: analyze ?? null, onEvent: ch });
  },
  termWrite: (id: number, data: string) => invoke<void>('term_write', { id, data }),
  termResize: (id: number, cols: number, rows: number) => invoke<void>('term_resize', { id, cols, rows }),
  termClose: (id: number) => invoke<void>('term_close', { id }),
  /** Asks where to save (dialog shown by the core) the documentation as one HTML file; null if cancelled. */
  exportDocs: () => invoke<string | null>('docs_export'),
  gitInfo: () => invoke<GitInfo>('git_info'),
  gitFetch: () => invoke<void>('git_fetch'),
  gitPull: (stash: boolean) => invoke<PullOutcome>('git_pull', { stash }),
  gitStashApply: () => invoke<PullOutcome>('git_stash_apply'),
  gitResolve: (path: string, side: Side) => invoke<void>('git_resolve', { path, side }),
  gitResolveTool: (path: string) => invoke<void>('git_resolve_tool', { path }),
  gitFinishMerge: () => invoke<void>('git_finish_merge'),
  gitAbortMerge: () => invoke<void>('git_abort_merge'),
  gitDraft: () => invoke<CommitDraft>('git_draft'),
  gitCommit: (message: string) => invoke<string>('git_commit', { message }),
  gitPush: () => invoke<PushOutcome>('git_push'),
  gitRefs: () => invoke<RefInfo[]>('git_refs'),
  gitDiff: (rev: string) => invoke<ReviewItem[]>('git_diff', { rev }),
  gitInit: (remote: string | null) => invoke<void>('git_init', { remote }),
  cloneScan: (path: string) => invoke<CloneScan>('clone_scan', { path }),
  gitProbe: (url: string) => invoke<RemoteScan>('git_probe', { url }),
  gitClone: (url: string, into: string) => invoke<void>('git_clone', { url, into }),
  /** Asks where to save (dialog shown by the core) and writes; resolves to the path, or null if cancelled. */
  exportDiagram: (name: string, image: { png: string } | { svg: string } | { pdf: string }) =>
    invoke<string | null>('export_diagram', { name, pngBase64: 'png' in image ? image.png : null, svg: 'svg' in image ? image.svg : null, pdfBase64: 'pdf' in image ? image.pdf : null }),
  /** One diagram as an HTML page with its tables' documentation; asks where to save. */
  exportDiagramHtml: (diagram: string, name: string) => invoke<string | null>('diagram_html_export', { diagram, name }),
};

export async function pickFolder(title: string): Promise<string | null> {
  const r = await open({ directory: true, multiple: false, title });
  return typeof r === 'string' ? r : null;
}

/** Without `extensions` every file can be chosen. */
export async function pickFile(title: string, name = '', extensions?: string[]): Promise<string | null> {
  const r = await open({ directory: false, multiple: false, title, ...(extensions && { filters: [{ name, extensions }] }) });
  return typeof r === 'string' ? r : null;
}

export function onReloaded(cb: (v: ProjectView) => void): Promise<UnlistenFn> {
  return listen<ProjectView>('project://reloaded', (e) => cb(e.payload));
}

/** An agent is reading these tables (`schema.name`), each for the given milliseconds from now. */
export function onReading(cb: (tables: Record<string, number>) => void): Promise<UnlistenFn> {
  return listen<Record<string, number>>('project://reading', (e) => cb(e.payload));
}

export function onBackgroundError(cb: (msg: string) => void): Promise<UnlistenFn[]> {
  return Promise.all(['project://save-failed', 'project://reload-failed', 'project://conflicts'].map((ev) => listen<string>(ev, (e) => cb(e.payload))));
}

export function onNotice(cb: (msg: string) => void): Promise<UnlistenFn> {
  return listen<string>('project://notice', (e) => cb(e.payload));
}

/** Tauri errors arrive as strings; anything else is stringified. */
export const errorText = (e: unknown) => (typeof e === 'string' ? e : e instanceof Error ? e.message : JSON.stringify(e));
