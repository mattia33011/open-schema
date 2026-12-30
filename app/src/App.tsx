import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode } from 'react';
import { ReactFlowProvider } from '@xyflow/react';
import type { ApplyResult, DbsImport, Dialect, DialectInfo, NameStyle, Op, ProjectView, QName, SourceDialect, Usage } from './api/bindings';
import { core, errorText, onBackgroundError, onNotice, onReading, onReloaded, pickFile, pickFolder, type AgentRow, type DatasourcesView } from './api/core';
import { cardinalityOps, linkOps, type Cardinality, type LinkKind } from './lib/links';
import { parseRecent, pushRecent } from './lib/recent';
import { applyPatch, autoLayout, createOps, diagramFolders, diagramList, folderError, freeSpot, layoutOf, layoutOps, MAIN_DIAGRAM, movedPath, newDiagramPath, newTable, nodeSize, parseKey, placeOps, schemasOf, tablesOf, tablesWithErrors, tkey, visibleColumns, type Hit, type Pos } from './lib/model';
import { useUpdate } from './components/useUpdate';
import { TopBar } from './components/TopBar';
import { Sidebar } from './components/Sidebar';
import { Canvas } from './components/Canvas';
import { Inspector } from './components/Inspector';
import { EmptyState } from './components/EmptyState';
import { DdlDialog } from './components/DdlDialog';
import { ImportReportDialog } from './components/ImportReportDialog';
import { DbsPickDialog } from './components/DbsPickDialog';
import { dbsProjects } from './lib/importing';
import { QuickSearch } from './components/QuickSearch';
import { DocsView } from './components/Docs';
import { ImportPanel } from './components/ImportPanel';
import { ImportDialog } from './components/ImportDialog';
import type { ReviewState } from './components/ImportReview';
import { acceptedSql, conflicts as conflictsOf, freeSpot as spotRightOf, ghostLayout, resolutionsFor, sameStatements } from './lib/importing';
import { ConfirmDialog, Loading, PromptDialog, Resizer, type MenuItem } from './components/ui';
import { ReviewBar, ReviewList } from './components/ReviewList';
import { useGit } from './components/useGit';
import { TerminalPanel, type Dock, type Launch } from './components/TerminalPanel';
import { AgentsDialog } from './components/AgentsDialog';
import { mergeReading, nextEnd, type Reading } from './lib/reading';
import { reviewGroups, reviewMarks, type ReviewGroup } from './lib/review';
import { linkable, pickEnv } from './lib/datasource';
import { NewProjectDialog } from './components/NewProjectDialog';
import { DatasourceDialog } from './components/DatasourceDialog';
import { EnvironmentsDialog } from './components/EnvironmentsDialog';
import { SyncDialog } from './components/SyncDialog';
import { ApplyDialog } from './components/ApplyDialog';
import { DiffDialog } from './components/DiffDialog';
import { TableRowsDialog } from './components/TableRowsDialog';
import { SchemaPickDialog } from './components/SchemaPickDialog';
import { SyncChoiceDialog } from './components/SyncChoiceDialog';
import { defaultSchema, showSchemas, shown as named } from './lib/names';
import { lang as currentLang, setLang, tr, useLang, type Lang } from './lib/lang';

/** DDL from another dialect waiting to be imported: pasted on the canvas, or in the Importa dialog. */
type Pending = { mode: 'canvas' | 'dialog'; source: string; at: Pos | null; dialect: SourceDialect | null; review: ReviewState | null };

type Confirm = { title: string; body: ReactNode; confirmLabel: string; danger?: boolean; onConfirm: () => void; onCancel?: () => void };

// Keys typed in a field, a drop-down list or a menu are theirs, not canvas shortcuts (N, Delete, Ctrl+Z…).
const isTyping = (e: KeyboardEvent) => e.target instanceof HTMLElement && (['INPUT', 'TEXTAREA', 'SELECT'].includes(e.target.tagName) || e.target.isContentEditable
  || !!e.target.closest('[role=combobox], [role=listbox], [role=menu]'));
const store = {
  get: (k: string) => { try { return localStorage.getItem(k) ?? undefined; } catch { return undefined; } },
  set: (k: string, v: string) => { try { localStorage.setItem(k, v); } catch { /* storage unavailable */ } },
};
const basename = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;

export default function App() {
  const lang = useLang();
  const [theme, setTheme] = useState<'dark' | 'light'>(() => (store.get('theme') === 'light' ? 'light' : 'dark'));
  const [view, setView] = useState<ProjectView | null>(null);
  const [dialects, setDialects] = useState<DialectInfo[]>([]);
  const [creating, setCreating] = useState(false);
  const dialect = dialects.find((d) => d.id === view?.dialect);
  showSchemas(dialect?.capabilities.schemas ?? true);
  const [selected, setSelected] = useState<string>();
  const [justAdded, setJustAdded] = useState<string>();
  const [error, setError] = useState<string>();
  useEffect(() => { core.dialects().then(setDialects, (e) => setError(errorText(e))); }, []);
  const [saving, setSaving] = useState(false);
  const [ddl, setDdl] = useState<string | null>(null);
  const [imported, setImported] = useState<DbsImport | null>(null);
  // After a clone without a Project: the `.dbs` models found, waiting for the user's pick.
  const [cloned, setCloned] = useState<{ root: string; files: string[] } | null>(null);
  const [confirm, setConfirm] = useState<Confirm | null>(null);
  const [prompt, setPrompt] = useState<Parameters<typeof PromptDialog>[0] | null>(null);
  const [current, setCurrent] = useState(MAIN_DIAGRAM);
  const [mode, setMode] = useState<'diagram' | 'docs'>('diagram');
  const [searching, setSearching] = useState(false);
  const [focus, setFocus] = useState<{ key: string; n: number }>();
  const [usages, setUsages] = useState<{ key: string; list: Usage[] }>();
  const [pending, setPending] = useState<Pending | null>(null);
  const [importing, setImporting] = useState(false);
  const [converting, setConverting] = useState(false);
  const [notice, setNotice] = useState<string>();
  const convertTimer = useRef<number>(undefined);
  const convertSeq = useRef(0);
  const [nameStyle, setNameStyle] = useState<NameStyle>(() => {
    const saved = store.get('importNameStyle');
    try { return saved ? (JSON.parse(saved) as NameStyle) : { lowercase: true, snake_case: true }; } catch { return { lowercase: true, snake_case: true }; }
  });
  const savingTimer = useRef<number>(undefined);
  // The agent's panel: there when something runs in it or there are changes to review; what runs goes on while it is hidden.
  const [running, setRunning] = useState(false);
  const update = useUpdate({ running });
  const [panelHidden, setPanelHidden] = useState(false);
  const [busy, setBusy] = useState(false);
  const [reviewKey, setReviewKey] = useState<string>();
  const [dock, setDock] = useState<Dock>(() => (store.get('termDock') === 'right' ? 'right' : 'bottom'));
  const [agentsOpen, setAgentsOpen] = useState(false);
  const [agents, setAgents] = useState<AgentRow[]>([]);
  const [launch, setLaunch] = useState<Launch>();
  const launches = useRef(0);
  // Datasources (SPEC §5): the environments of the Project, the chosen one, and the open dialog.
  const [dsState, setDsState] = useState<{ root: string; view: DatasourcesView }>();
  const [envName, setEnvName] = useState(() => store.get('environment'));
  const [way, setWay] = useState<'sync' | 'apply'>('sync');
  const [schemas, setSchemas] = useState<string[]>([]);
  const [reading, setReading] = useState<string>(); // key of the table whose rows are being read
  const [dsDialog, setDsDialog] = useState<'config' | 'envs' | 'choose' | 'pick' | 'sync' | 'apply' | 'diff'>();
  const [lastAgent, setLastAgent] = useState(() => store.get('lastAgent'));
  // Panel sizes, dragged with the mouse and kept for the next start.
  const [sizes, setSizes] = useState(() => {
    const def = { sidebar: 240, inspector: 420, side: 440, term: 280, diagrams: 0 };
    try { return { ...def, ...JSON.parse(store.get('panelSizes') ?? '{}') } as typeof def; } catch { return def; }
  });
  const resize = (k: keyof typeof sizes) => (v: number) => setSizes((s) => { const n = { ...s, [k]: v }; store.set('panelSizes', JSON.stringify(n)); return n; });
  const big = () => Math.max(400, Math.round(window.innerWidth * 0.7));

  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    store.set('theme', theme);
  }, [theme]);
  // Tables an agent is reading, each outlined for a few seconds.
  const [agentReading, setAgentReading] = useState<Reading>(() => new Map());
  useEffect(() => {
    const wait = nextEnd(agentReading, Date.now());
    if (wait === undefined) return undefined;
    const timer = window.setTimeout(() => setAgentReading((r) => mergeReading(r, Date.now())), wait + 20);
    return () => window.clearTimeout(timer);
  }, [agentReading]);
  // External changes (an editor, git, an agent) arrive as a full reload of the view.
  useEffect(() => {
    const subs = [onReloaded((v) => setView(v)), onBackgroundError((m) => setError(m)), onNotice((m) => setNotice(m)), onReading((t) => setAgentReading((r) => mergeReading(r, Date.now(), t)))];
    return () => { subs.forEach((p) => p.then((u) => (Array.isArray(u) ? u.forEach((f) => f()) : u()))); };
  }, []);

  const [recents, setRecents] = useState(() => parseRecent(store.get('recentProjects'), store.get('lastProject')));
  const remember = (l: string[]) => { setRecents(l); store.set('recentProjects', JSON.stringify(l)); };
  const opened = (v: ProjectView) => {
    setView(v);
    setCurrent(MAIN_DIAGRAM);
    setSelected(undefined);
    setError(undefined);
    remember(pushRecent(recents, v.root));
  };
  // Opening a big Project takes a while: say so (cleared together with the new view, in one render).
  const [loading, setLoading] = useState<string>();
  const tryOpen = async (f: () => Promise<ProjectView>, label = tr('Apertura del Progetto…', 'Opening the Project…')) => {
    setLoading(label);
    try { opened(await f()); } catch (e) { setError(errorText(e)); } finally { setLoading(undefined); }
  };
  const openProject = async () => { const p = await pickFolder(tr('Apri Progetto', 'Open Project')); if (p) await tryOpen(() => core.open(p)); };
  const importDbs = async () => {
    const file = await pickFile(tr('Modello DbSchema da importare', 'DbSchema model to import'), 'DbSchema', ['dbs']);
    if (!file) return;
    const dir = await pickFolder(tr('Cartella vuota per il nuovo Progetto', 'Empty folder for the new Project'));
    if (!dir) return;
    setLoading(tr('Importazione del modello…', 'Importing the model…'));
    try {
      const r = await core.importDbs(file, dir);
      opened(await core.open(dir));
      setImported(r);
    } catch (e) { setError(errorText(e)); } finally { setLoading(undefined); }
  };
  // A fresh clone: open its Project; without one, offer the `.dbs` models it holds.
  const afterClone = async (root: string) => {
    setLoading(tr('Lettura del repository…', 'Reading the repository…'));
    try {
      const scan = await core.cloneScan(root);
      if (scan.project) {
        opened(await core.open(scan.project));
        if (scan.projects.length > 1) setNotice(tr('Il repository contiene {0} Progetti: aperto {1}', 'The repository holds {0} Projects: opened {1}', scan.projects.length, basename(scan.project)));
      } else if (scan.dbs.length) setCloned({ root, files: scan.dbs });
      else setError(tr('Il repository non contiene né un Progetto open-schema né file .dbs', 'The repository holds neither an open-schema Project nor .dbs files'));
    } catch (e) { setError(errorText(e)); } finally { setLoading(undefined); }
  };
  const importCloned = async (files: string[]) => {
    const { root } = cloned!;
    setCloned(null);
    setLoading(tr('Importazione dei modelli…', 'Importing the models…'));
    const failed: string[] = [];
    let first: { dir: string; report: DbsImport } | undefined;
    for (const { file, dir } of dbsProjects(root, files)) {
      try {
        const report = await core.importDbs(file, dir);
        first ??= { dir, report };
      } catch (e) { failed.push(`${basename(file)}: ${errorText(e)}`); }
    }
    try {
      if (first) { opened(await core.open(first.dir)); setImported(first.report); }
      if (failed.length) setError(tr('Non importati: {0}', 'Not imported: {0}', failed.join(' · ')));
    } catch (e) { setError(errorText(e)); } finally { setLoading(undefined); }
  };
  const createProject = async (dialect: Dialect) => { setCreating(false); const p = await pickFolder(tr('Cartella del nuovo Progetto', 'Folder for the new Project')); if (p) await tryOpen(() => core.create(p, basename(p), dialect), tr('Creazione del Progetto…', 'Creating the Project…')); };

  const done = (r: ApplyResult) => {
    setView((v) => (v ? applyPatch(v, r.patch, r) : v));
    // Autosave runs ~1 s after the last edit in the core; mirror it in the UI.
    setSaving(true);
    window.clearTimeout(savingTimer.current);
    savingTimer.current = window.setTimeout(() => setSaving(false), 1300);
  };

  /** Sends ops to the core; resolves to an error message (also shown), or undefined. */
  // The core speaks the same language: the problems on screen are read again in the new one.
  const changeLang = (l: Lang) => {
    if (l === currentLang()) return;
    setLang(l);
    void core.setLanguage(l).then(() => (view ? core.view().then((v) => { if (v) setView(v); }) : undefined)).catch((e) => setError(errorText(e)));
  };

  const apply = useCallback(async (ops: Op[], key?: string): Promise<string | undefined> => {
    try {
      done(await core.apply(ops, key));
      setError(undefined);
      return undefined;
    } catch (e) {
      const msg = errorText(e);
      setError(msg);
      return msg;
    }
  }, []);

  const travel = async (dir: 'undo' | 'redo') => {
    try { done(await (dir === 'undo' ? core.undo() : core.redo())); setError(undefined); } catch (e) { setError(errorText(e)); }
  };

  const tables = useMemo(() => view?.tables ?? [], [view]);
  const review = useMemo(() => view?.review ?? [], [view]);
  const git = useGit({ root: view?.root, reviewCount: review.length, onError: setError, onNotice: setNotice, onOpen: (p) => void afterClone(p) });
  const exportDocs = async () => {
    try { const p = await core.exportDocs(); if (p) setNotice(tr('Documentazione esportata in {0}', 'Documentation exported to {0}', p)); } catch (e) { setError(errorText(e)); }
  };
  // The labels are part of the groups: a new language makes them again.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const groups = useMemo(() => reviewGroups(review), [review, lang, dialect]);
  const marks = useMemo(() => reviewMarks(groups), [groups]);
  const hasPanel = running || review.length > 0, panelOn = hasPanel && !panelHidden;
  if (!hasPanel && panelHidden) setPanelHidden(false); // hidden once, not for the next agent or the next changes
  const side: Dock = running ? dock : 'right';
  const readAgents = () => void core.agentsStatus().then((s) => setAgents(s.agents), () => {});
  /** Closed for good (nothing left running, or another Project): the next opening starts from nothing. */
  const endTerminal = () => { setRunning(false); setLaunch(undefined); };
  const startAgents = (list: Launch['list']) => {
    setRunning(true);
    setPanelHidden(false);
    const n = ++launches.current;
    setLaunch({ n, list });
  };
  const startAgent = (a: AgentRow) => {
    // On the right, next to the diagram, unless the user chose a side.
    if (!store.get('termDock')) moveDock('right');
    startAgents([{ title: a.name, launch: a.launch }]);
  };
  const moveDock = (d: Dock) => { setDock(d); store.set('termDock', d); };
  // Linked agents are read when a Project opens: the "Analizza" button depends on them.
  const root = view?.root;
  useEffect(() => { if (root) void core.agentsStatus().then((s) => setAgents(s.agents), () => {}); }, [root]);
  // Kept with the Project it was read for: after opening another one the old list is not shown.
  const ds = dsState && dsState.root === root ? dsState.view : undefined;
  const setDs = useCallback((v: DatasourcesView) => root && setDsState({ root, view: v }), [root]);
  useEffect(() => { if (root) void core.dsList().then(setDs, (e) => setNotice(errorText(e))); }, [root, setDs]);
  const env = ds && pickEnv(ds.environments, envName);
  const readData = env?.datasource ? (k: string) => setReading(k) : undefined; // no datasource for the environment: no reading
  const chooseEnv = (name: string) => { setEnvName(name); store.set('environment', name); };
  const dsLabels = useMemo(() => Object.fromEntries((ds?.datasources ?? []).map((d) => [d.id, d.name || d.id])), [ds]);
  // The diagram on screen; back to "Tutte le tabelle" when it disappears (deleted, undone, reloaded).
  const diagramPath = view && (current === MAIN_DIAGRAM || view.diagrams[current]) ? current : MAIN_DIAGRAM;
  const diagram = view?.diagrams[diagramPath];
  const shown = useMemo(() => (view ? tablesOf(view, diagramPath) : []), [view, diagramPath]);
  const layout = useMemo(() => layoutOf(shown, diagram?.entities ?? []), [shown, diagram]);
  const bad = useMemo(() => tablesWithErrors(tables, view?.issues ?? []), [view, tables]);

  const addTable = async (schema: string, at?: Pos) => {
    if (!view) return;
    const t = newTable(view, schema, dialect?.capabilities);
    const placed = shown.map((x) => ({ ...(layout.get(tkey(x)) ?? { x: 0, y: 0 }), ...nodeSize(x) }));
    const pos = freeSpot(placed, nodeSize(t), at ?? { x: 40, y: 40 });
    const err = await apply([{ kind: 'Model', op: 'CreateTable', table: t }, ...placeOps(view, tkey(t), pos, diagramPath, layout)]);
    if (!err) { setSelected(tkey(t)); setJustAdded(tkey(t)); setFocus((f) => ({ key: tkey(t), n: (f?.n ?? 0) + 1 })); }
  };

  // What uses the selected table, for the Inspector and the drop/rename impact.
  useEffect(() => {
    if (!selected || !view?.tables.some((t) => tkey(t) === selected)) return;
    let live = true;
    core.usages(parseKey(selected, view.tables), null).then((list) => live && setUsages({ key: selected, list }), () => live && setUsages({ key: selected, list: [] }));
    return () => { live = false; };
  }, [selected, view]);
  const usagesOf = (key: string) => (usages?.key === key ? usages.list : undefined);
  /** Views, functions and triggers keep their text: after a rename or drop they must be fixed by hand. */
  const byHand = (key: string) => (usagesOf(key) ?? []).filter((u) => ['view', 'function', 'trigger'].includes(u.kind));
  const handList = (list: Usage[]) => (list.length ? <><br /><br />{tr('Da aggiornare a mano: ', 'To update by hand: ')}<span className="mono">{list.map((u) => named(u.object)).join(', ')}</span>.</> : null);

  /** Renames (or moves to another schema). When views, functions or triggers use the table, the user
   * confirms first; the promise resolves once the answer is in (an error text when cancelled). */
  const renameTable = async (key: string, to: QName): Promise<string | undefined> => {
    const q = parseKey(key, tables), dest = `${to.schema}.${to.name}`;
    const go = async () => {
      const err = await apply([{ kind: 'Model', op: 'RenameTable', table: q, new_name: to }]);
      if (!err) setSelected(dest);
      return err;
    };
    const known = usagesOf(key) ?? (await core.usages(q, null).catch(() => [] as Usage[]));
    const hand = known.filter((u) => ['view', 'function', 'trigger'].includes(u.kind));
    if (!hand.length) return go();
    return new Promise((resolve) => {
      let answered = false;
      setConfirm({
        title: tr('Rinominare {0} in {1}?', 'Rename {0} to {1}?', named(key), named(dest)), confirmLabel: tr('Rinomina', 'Rename'),
        body: <>{tr('Chiavi esterne, indici e diagrammi si aggiornano da soli; il nome precedente resta come ', 'Foreign keys, indexes and diagrams update by themselves; the previous name stays as ')}<span className="mono">@prior</span>.{handList(hand)}{tr(' Saranno segnalati come riferimenti da aggiornare.', ' They will be reported as references to update.')}</>,
        onConfirm: () => { answered = true; void go().then(resolve); },
        onCancel: () => { if (!answered) resolve(tr('Rinomina annullata', 'Rename cancelled')); },
      });
    });
  };

  const askDeleteTable = (key: string) => {
    const refs = tables.filter((t) => tkey(t) !== key && t.foreign_keys.some((f) => `${f.ref_table.schema}.${f.ref_table.name}` === key)).map(tkey);
    setConfirm({
      title: tr('Eliminare {0}?', 'Delete {0}?', named(key)), confirmLabel: tr('Elimina tabella', 'Delete table'), danger: true,
      body: <>{tr('Il file della tabella viene rimosso dal Progetto', 'The table\'s file is removed from the Project')}{refs.length ? <>{tr(', insieme alle chiavi esterne di ', ', together with the foreign keys of ')}<span className="mono">{refs.map(named).join(', ')}</span></> : ''}{tr('. Puoi annullare con Ctrl+Z.', '. You can undo it with Ctrl+Z.')}{handList(byHand(key))}</>,
      onConfirm: async () => { if (!(await apply([{ kind: 'Model', op: 'DropTable', table: parseKey(key, tables) }]))) setSelected(undefined); },
    });
  };

  // Diagrams: create, rename (display name), delete; "Tutte le tabelle" is always there.
  const diagramNames = (except?: string) => diagramList(view!).filter((d) => d.path !== except).map((d) => d.name.toLowerCase());
  const newDiagram = (folder = '') => setPrompt({
    title: tr('Nuovo diagramma', 'New diagram'), label: tr('Nome', 'Name'), confirmLabel: tr('Crea', 'Create'), onClose: () => setPrompt(null),
    folder: { initial: folder, options: diagramFolders(view!) },
    check: (v) => (diagramNames().includes(v.trim().toLowerCase()) ? tr('Esiste già un diagramma con questo nome.', 'A diagram with this name already exists.') : undefined),
    onConfirm: async (name, dir) => {
      const path = newDiagramPath(view!, name, dir);
      if (!(await apply([{ kind: 'Diagram', op: 'CreateDiagram', path, name }]))) setCurrent(path);
    },
  });
  // A folder is only a path prefix: it appears with its first diagram.
  const newFolder = () => setPrompt({
    title: tr('Nuova cartella', 'New folder'), label: tr('Nome della cartella', 'Folder name'), confirmLabel: tr('Continua', 'Continue'), onClose: () => setPrompt(null),
    check: (v) => folderError(v.trim()) ?? (diagramFolders(view!).includes(v.trim()) ? tr('Esiste già una cartella con questo nome.', 'A folder with this name already exists.') : undefined),
    // The dialog closes itself after this: the next one opens right after.
    onConfirm: (name) => { setTimeout(() => newDiagram(name.trim()), 0); },
  });
  // Rename and move share one dialog; a move keeps the file name, so only the folder changes.
  const renameDiagram = (path: string) => setPrompt({
    title: tr('Rinomina o sposta diagramma', 'Rename or move diagram'), label: tr('Nome', 'Name'), initial: view!.diagrams[path]?.diagram ?? '', confirmLabel: tr('Salva', 'Save'), onClose: () => setPrompt(null),
    folder: { initial: path.slice('diagrams/'.length).split('/').slice(0, -1).join('/'), options: diagramFolders(view!) },
    check: (v) => (diagramNames(path).includes(v.trim().toLowerCase()) ? tr('Esiste già un diagramma con questo nome.', 'A diagram with this name already exists.') : undefined),
    onConfirm: async (name, dir) => {
      const to = movedPath(path, dir);
      if (!(await apply([{ kind: 'Diagram', op: 'RenameDiagram', path, name, new_path: to === path ? null : to }])) && current === path) setCurrent(to);
    },
  });
  const moveDiagram = async (path: string, folder: string) => {
    const to = movedPath(path, folder);
    if (to === path) return;
    if (!(await apply([{ kind: 'Diagram', op: 'RenameDiagram', path, name: view!.diagrams[path]!.diagram, new_path: to }])) && current === path) setCurrent(to);
  };
  // A folder is only a path prefix: renaming or emptying it renames every diagram under it, in one undo step.
  const moveFolder = async (folder: string, to: string) => {
    const from = `diagrams/${folder}/`;
    const dest = to.trim().replace(/^\/+|\/+$/g, '');
    if (dest === folder) return;
    const moved = Object.keys(view!.diagrams).filter((p) => p.startsWith(from)).map((path) => ({ path, to: `diagrams/${dest ? `${dest}/` : ''}${path.slice(from.length)}` }));
    if (!moved.length) return;
    const failed = await apply(moved.map((m) => ({ kind: 'Diagram' as const, op: 'RenameDiagram' as const, path: m.path, name: view!.diagrams[m.path]!.diagram, new_path: m.to })));
    const cur = moved.find((m) => m.path === current);
    if (!failed && cur) setCurrent(cur.to);
  };
  const folderMenu = (folder: string, to: string | null) => (to === null
    ? setPrompt({ title: tr('Rinomina cartella', 'Rename folder'), label: tr('Nome della cartella', 'Folder name'), initial: folder, confirmLabel: tr('Salva', 'Save'), onClose: () => setPrompt(null),
      check: (v) => (/[\\:*?"<>|]|\.\./.test(v) ? tr('Il nome contiene caratteri non validi.', 'The name contains characters that are not allowed.') : undefined), onConfirm: (name) => moveFolder(folder, name) })
    : void moveFolder(folder, to));
  const deleteDiagram = (path: string) => setConfirm({
    title: tr('Eliminare il diagramma {0}?', 'Delete the diagram {0}?', view!.diagrams[path]?.diagram ?? path), confirmLabel: tr('Elimina diagramma', 'Delete diagram'), danger: true,
    body: <>{tr('Le tabelle restano nello Schema SQL: si perde solo la loro disposizione in questo diagramma. Puoi annullare con Ctrl+Z.', 'The tables stay in the SQL Schema: only their layout in this diagram is lost. You can undo it with Ctrl+Z.')}</>,
    onConfirm: () => apply([{ kind: 'Diagram', op: 'DeleteDiagram', path }]),
  });

  // Canvas actions.
  const arrange = () => {
    if (!view) return;
    const entities = new Map((diagram?.entities ?? []).map((e) => [e.ref, e]));
    void apply(layoutOps(view, diagramPath, autoLayout(shown, (t) => visibleColumns(t, entities.get(tkey(t)), diagram?.show ?? 'columns'))));
  };
  const link = (from: string, fromCol: string, to: string, toCol: string | undefined, kind: LinkKind) => {
    const r = linkOps(view!, from, fromCol, to, toCol, kind);
    if ('error' in r) setError(r.error);
    else void apply(r.ops);
  };
  const setCardinality = (table: string, fk: string, want: Cardinality) => {
    const t = tables.find((x) => tkey(x) === table)!;
    const r = cardinalityOps(tables, t, t.foreign_keys.find((f) => f.name === fk)!, want);
    if ('error' in r) setError(r.error);
    else if (r.ops.length) void apply(r.ops);
  };
  const diagramFileName = diagramPath === MAIN_DIAGRAM ? tr('tutte-le-tabelle', 'all-tables') : diagramPath.split('/').pop()!.replace(/\.yaml$/, '');
  const exportDiagramHtml = async () => {
    try {
      const path = await core.exportDiagramHtml(diagramPath, diagramFileName);
      if (path) setNotice(tr('Esportato in {0}', 'Exported to {0}', path));
    } catch (e) { setError(errorText(e)); }
  };
  const exportDiagram = async (image: { png: string } | { svg: string } | { pdf: string }) => {
    const name = diagramFileName;
    try {
      const path = await core.exportDiagram(name, image);
      if (path) setNotice(tr('Esportato in {0}', 'Exported to {0}', path));
    } catch (e) { setError(errorText(e)); }
  };
  const goTo = (h: Hit) => {
    if (diagramPath !== MAIN_DIAGRAM && !shown.some((t) => tkey(t) === h.table)) setCurrent(MAIN_DIAGRAM);
    setSelected(h.table);
    setFocus((f) => ({ key: h.table, n: (f?.n ?? 0) + 1 }));
  };

  const accept = (g: ReviewGroup['items'], op: 'Accept' | 'Reject' = 'Accept') => apply([{ kind: 'Review', op, targets: g.map((i) => i.target) }]);
  /** Opens a group of changes in the panel and brings its table on screen. */
  const showChange = (key?: string) => {
    setReviewKey(key);
    const k = groups.find((g) => g.key === key)?.table;
    if (mode !== 'diagram' || !k || !tables.some((t) => tkey(t) === k)) return;
    if (diagramPath !== MAIN_DIAGRAM && !shown.some((t) => tkey(t) === k)) setCurrent(MAIN_DIAGRAM);
    setSelected(undefined);
    setFocus((f) => ({ key: k, n: (f?.n ?? 0) + 1 }));
  };
  /** From the bar on the diagram: answers, then goes to the next one. */
  const answer = async (g: ReviewGroup, op: 'Accept' | 'Reject') => {
    const i = groups.indexOf(g), next = groups[i + 1] ?? groups[i - 1];
    if (!(await accept(g.items, op)) && next) showChange(next.key);
  };

  // "Analizza" (SPEC §7.2): a new agent tab with the analyze prompt, on the diagram, the Project or one table.
  const analyzers = agents.filter((a) => a.linked && a.found && a.prompt_arg !== null);
  const analyzer = analyzers.find((a) => a.id === lastAgent) ?? analyzers[0];
  const analyze = (table?: string, id = analyzer?.id) => {
    const a = analyzers.find((x) => x.id === id);
    if (!a) return setError(tr('Nessun coding agent collegato e installato può avviare l’analisi: usa "Collega coding agent".', 'No connected and installed coding agent can start the analysis: use "Connect coding agent".'));
    setLastAgent(a.id);
    store.set('lastAgent', a.id);
    const scope = table ? [table] : diagramPath === MAIN_DIAGRAM ? [] : shown.map(tkey);
    // An empty list means the whole Project: an empty diagram has nothing to analyze.
    if (!table && diagramPath !== MAIN_DIAGRAM && !scope.length) return setError(tr('Il diagramma è vuoto: aggiungi delle tabelle o analizza da "Tutte le tabelle".', 'The diagram is empty: add some tables, or analyze from "All tables".'));
    startAgents([{ title: tr('Analisi · {0}', 'Analysis · {0}', a.name), launch: a.launch, analyze: scope }]);
  };
  const analysis = agents.some((a) => a.linked) ? { label: diagramPath === MAIN_DIAGRAM ? tr('Analizza il Progetto', 'Analyze the Project') : tr('Analizza il diagramma', 'Analyze the diagram'), agents: analyzers, last: analyzer?.id, onStart: (id: string) => analyze(undefined, id) } : undefined;
  const exporter = useRef<(kind: 'png' | 'svg' | 'pdf') => void>(null);

  const closeProject = async () => {
    await core.close().catch((e) => setError(errorText(e)));
    endTerminal(); // its shells were in the closed Project
    setView(null);
    setSelected(undefined);
  };

  // Import from other dialects (SPEC §3.5): convert in the core, review, then one undoable apply.
  const convertNow = async (p: Pending, style = nameStyle) => {
    if (!p.source.trim()) { convertSeq.current++; setConverting(false); return setPending({ ...p, review: null }); }
    try {
      const seq = ++convertSeq.current;
      setConverting(true);
      const conversion = await core.convert(p.source, p.dialect, 'public', style);
      if (seq !== convertSeq.current) return; // a newer request (text, dialect or style) is under way
      setConverting(false);
      // Accepted alternatives are kept only while the statements are the same ones.
      setPending((cur) => cur && { ...cur, review: { conversion, accepted: sameStatements(conversion, cur.review?.conversion) ? cur.review!.accepted : new Set(), chosen: cur.review?.chosen ?? {} } });
    } catch (e) { setConverting(false); setError(errorText(e)); }
  };
  const startImport = (p: Pending) => { setPending(p); setSelected(undefined); void convertNow(p); };
  const editSource = (source: string) => {
    if (!pending) return;
    const p = { ...pending, source };
    setPending(p);
    setConverting(true); // the shown result is for the old text until the new one arrives
    window.clearTimeout(convertTimer.current);
    convertTimer.current = window.setTimeout(() => void convertNow(p), 300);
  };
  const changeStyle = (style: NameStyle) => {
    setNameStyle(style);
    store.set('importNameStyle', JSON.stringify(style));
    if (pending) void convertNow(pending, style);
  };
  const setDialect = (dialect: SourceDialect) => { if (pending) { const p = { ...pending, dialect }; setPending(p); void convertNow(p); } };
  const importConflicts = useMemo(() => (pending?.review ? conflictsOf(pending.review.conversion.tables, tables) : []), [pending, tables]);
  const ghosts = useMemo(() => {
    if (pending?.mode !== 'canvas' || !pending.review || !pending.at) return undefined;
    const kept = new Set(importConflicts.filter((k) => (pending.review!.chosen[k] ?? 'rename') !== 'rename'));
    return { tables: pending.review.conversion.tables, layout: ghostLayout(pending.review.conversion.tables, pending.at, kept), conflicts: new Set(importConflicts) };
  }, [pending, importConflicts]);
  const doImport = async () => {
    if (!pending?.review || converting) return;
    const { conversion, accepted, chosen } = pending.review;
    setImporting(true);
    try {
      if (!diagram && shown.length && (await apply(createOps(diagramPath, layout)))) return;
      const at = pending.at ?? spotRightOf(layout, shown);
      const r = await core.importApply(acceptedSql(conversion.statements, accepted), resolutionsFor(importConflicts, chosen), { diagram: diagramPath, x: at.x, y: at.y });
      done(r.result);
      setPending(null);
      setError(undefined);
      setNotice(r.skipped.length ? tr('Già nel Progetto, non importati: {0}', 'Already in the Project, not imported: {0}', r.skipped.join(', ')) : undefined);
    } catch (e) { setError(errorText(e)); } finally { setImporting(false); }
  };

  const showDdl = async () => { try { setDdl(await core.ddl()); } catch (e) { setError(errorText(e)); } };

  // Keyboard: Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y, Canc elimina la tabella selezionata, N nuova tabella, Esc deseleziona.
  const keyRef = useRef<(e: KeyboardEvent) => void>(() => {});
  useEffect(() => {
    keyRef.current = (e: KeyboardEvent) => {
      // With a dialog open the keys are its own: nothing acts on what is underneath.
      if (document.querySelector('[aria-modal="true"]')) return;
      if (pending && e.key === 'Escape') { setPending(null); return; }
      if (!view || isTyping(e)) return;
      const mod = e.ctrlKey || e.metaKey, k = e.key.toLowerCase();
      if (mod && k === 'k') { e.preventDefault(); setSearching(true); return; }
      if (mode === 'docs') return; // the canvas shortcuts act on the diagram, which is not on screen
      if (mod && k === 'z') { e.preventDefault(); travel(e.shiftKey ? 'redo' : 'undo'); }
      else if (mod && k === 'y') { e.preventDefault(); travel('redo'); }
      else if (!mod && (e.key === 'Delete' || e.key === 'Backspace') && selected) { e.preventDefault(); askDeleteTable(selected); }
      else if (!mod && !e.altKey && k === 'n') { e.preventDefault(); addTable(selected ? parseKey(selected, tables).schema : defaultSchema()); }
      else if (e.key === 'Escape') setSelected(undefined);
    };
  });
  useEffect(() => {
    const on = (e: KeyboardEvent) => keyRef.current(e);
    window.addEventListener('keydown', on);
    return () => window.removeEventListener('keydown', on);
  }, []);

  const exportItems: MenuItem[] = [
    ...(mode === 'diagram' ? [
      { heading: tr('Diagramma', 'Diagram') },
{ label: tr('Immagine PNG', 'PNG image'), onClick: () => exporter.current?.('png') },
      { label: tr('Immagine SVG', 'SVG image'), onClick: () => exporter.current?.('svg') },
      { label: tr('Documento PDF', 'PDF document'), onClick: () => exporter.current?.('pdf') },
      { label: tr('Pagina HTML esplorabile', 'Explorable HTML page'), title: tr('Il diagramma con zoom e spostamento, e sotto la documentazione delle sue tabelle', 'The diagram with zoom and pan, and below it the documentation of its tables'), onClick: () => void exportDiagramHtml() },
      'sep' as const,
    ] : []),
    { heading: tr('Progetto', 'Project') },
    { label: tr('Documentazione HTML', 'HTML documentation'), title: tr('Un solo file HTML da aprire offline', 'A single HTML file to open offline'), onClick: () => void exportDocs() },
    { label: tr('DDL completo', 'Full DDL'), title: tr('Lo script .sql dell’intero schema', 'The .sql script of the whole schema'), onClick: () => void showDdl() },
  ];
  // Until it is resized, the Diagrammi section is as tall as its list (180 was the old fixed default, kept in saved sizes).
  const diagramRows = view ? diagramList(view) : [];
  const diagramsHeight = sizes.diagrams && sizes.diagrams !== 180 ? sizes.diagrams : Math.min(240, 48 + 26 * (diagramRows.length + new Set(diagramRows.map((d) => d.folder).filter(Boolean)).size));

  const floating = panelOn && side === 'right'; // the table is a card on the diagram: the right side is the agent's
  const selTable = tables.find((t) => tkey(t) === selected);
  const errors = view?.issues.filter((i) => i.severity === 'Error').length ?? 0;
  const warnings = view?.issues.filter((i) => i.severity === 'Warning').length ?? 0;
  const relations = tables.reduce((n, t) => n + t.foreign_keys.length, 0);

  return (
    <ReactFlowProvider>
      <div className="app" aria-busy={!!loading} style={{ '--sidebar-w': `${sizes.sidebar}px`, '--inspector-w': `${sizes.inspector}px`, '--side-w': `${sizes.side}px`, '--term-h': `${sizes.term}px` } as React.CSSProperties}>
        {loading && <Loading label={loading} />}
        <TopBar
          projectName={view?.name} saving={saving} canUndo={!!view?.can_undo} canRedo={!!view?.can_redo}
          onUndo={() => travel('undo')} onRedo={() => travel('redo')} onDdl={showDdl}
          onImport={dialect?.capabilities.import === false ? undefined : () => startImport({ mode: 'dialog', source: '', at: null, dialect: null, review: null })}
          mode={mode} onMode={setMode}
          onOpenOther={openProject} onCloseProject={view ? closeProject : undefined}
          theme={theme} onTheme={setTheme} lang={lang} onLang={changeLang} onUpdates={update.open}
          agentPanel={hasPanel ? (panelOn ? 'shown' : 'hidden') : undefined} onAgentPanel={() => setPanelHidden(panelOn)} agentBusy={busy || agentReading.size > 0} toReview={review.length}
          agents={agents} onAgentList={readAgents} onAgentStart={startAgent} onShell={() => startAgents([{ title: 'Shell', launch: null }])} onAgents={() => setAgentsOpen(true)}
          envs={ds?.environments} env={env} datasources={dsLabels} onEnv={chooseEnv}
          linkable={ds && view ? linkable(ds.datasources, view.dialect, env?.datasource).map((d) => ({ id: d.id, label: d.name || d.id })) : undefined}
          onLink={(id) => env && void core.targetSet(env.name, id).then(setDs, (e) => setNotice(errorText(e)))}
          onDatasources={() => setDsDialog('config')} onEnvironments={() => setDsDialog('envs')} onSync={() => setDsDialog('choose')} onDiff={() => setDsDialog('diff')}
          git={git.menu} onExportDocs={exportDocs} exports={view ? exportItems : undefined} analysis={analysis}
        />
        {view && git.banner}
        <div className={`workspace dock-${side}`}>
        <div className="body">
          {view && mode === 'docs' ? (
            <DocsView view={view} selected={selected} usages={selected ? usagesOf(selected) : undefined} onSelect={setSelected}
              onComment={(t, column, comment) => apply([{ kind: 'Model', op: 'SetComment', table: t.name, column, comment: comment || null }], `${tkey(t)}.doc.${column ?? ''}`)}
              onShowInDiagram={(k) => { setMode('diagram'); goTo({ table: k, label: k }); }} />
          ) : view ? (
            <>
              <Sidebar steps={[
                { label: tr('Crea il Progetto', 'Create the Project'), done: true },
                { label: tr('Disegna il primo diagramma', 'Draw the first diagram'), done: Object.keys(view.diagrams).length > 0, go: () => newDiagram() },
                { label: tr('Collega un database', 'Connect a database'), done: !!env?.datasource, go: () => setDsDialog('config') },
                { label: tr('Allinea modello e database', 'Align model and database'), done: !!ds && Object.keys(ds.baselines).length > 0, go: env?.datasource ? () => setDsDialog('choose') : undefined },
              ]} view={view} selected={selected} bad={bad} onSelect={setSelected} onAddTable={(s) => addTable(s)}
                diagram={diagramPath} onDiagram={(p) => { setCurrent(p); setSelected(undefined); }} onNewDiagram={newDiagram} onMoveDiagram={(p, f) => void moveDiagram(p, f)} onMoveFolder={folderMenu} onNewFolder={newFolder} onRenameDiagram={renameDiagram} onDeleteDiagram={deleteDiagram}
                diagramsHeight={diagramsHeight} onDiagramsHeight={resize('diagrams')} />
              <Resizer edge="right" label={tr('Larghezza della barra laterale', 'Sidebar width')} value={sizes.sidebar} min={170} max={600} onChange={resize('sidebar')} />
              <Canvas tables={shown} layout={layout} bad={bad} review={marks} reading={agentReading} reviewAt={groups.find((g) => g.key === reviewKey)?.table}
                reviewBar={groups.length > 0 && !pending && <ReviewBar groups={groups} at={reviewKey} onGo={(g) => showChange(g.key)} onAccept={(g) => void answer(g, 'Accept')} onReject={(g) => void answer(g, 'Reject')} />}
                selected={selected} onSelect={setSelected}
                onMoved={(k, p) => apply(placeOps(view, k, p, diagramPath, layout), `move:${k}`)} onAddTable={(at) => addTable(selected ? parseKey(selected, tables).schema : defaultSchema(), at)}
                ghosts={ghosts} onDdl={pending?.mode === 'dialog' || dialect?.capabilities.import === false ? undefined : (source, at) => startImport({ mode: 'canvas', source, at, dialect: null, review: null })}
                diagram={diagram} path={diagramPath}
                onDiagramOps={(ops, key) => apply([...(diagram ? [] : createOps(diagramPath, layout)), ...ops], key)}
                onAskName={(title, initial, done) => setPrompt({ title, label: tr('Nome', 'Name'), initial, confirmLabel: 'OK', onConfirm: done, onClose: () => setPrompt(null) })}
                onLink={link} onCardinality={setCardinality} onDeleteTable={askDeleteTable} onReadData={readData}
                onDropFk={(table, name) => void apply([{ kind: 'Model', op: 'DropForeignKey', table: parseKey(table, tables), name }])}
                onAnalyze={analyzer ? analyze : undefined}
                onAutoLayout={arrange} onExport={(img) => void exportDiagram(img)} exporter={exporter} focus={focus} onFocused={() => setFocus(undefined)} />
              {((pending?.mode === 'canvas' && pending.review) || (selTable && !pending && !floating)) && (
                <Resizer edge="left" label={tr('Larghezza del pannello proprietà', 'Properties panel width')} value={sizes.inspector} min={340} max={big()} onChange={resize('inspector')} />
              )}
              {pending?.mode === 'canvas' && pending.review && (
                <ImportPanel state={pending.review} conflicts={importConflicts} busy={importing || converting}
                  onChange={(review) => setPending({ ...pending, review })} onDialect={setDialect} style={nameStyle} onStyle={changeStyle} onImport={doImport} onCancel={() => setPending(null)} />
              )}
              {selTable && dialect && !pending && (
                <Inspector key={selected} floating={floating} table={selTable} onReadData={readData && (() => readData(selected!))} tables={tables} schemas={schemasOf(view)} caps={dialect.capabilities} autoFocusName={justAdded === selected}
                  onOps={async (ops, key) => {
                    const err = await apply(ops, key);
                    // A rename changes the key: follow the table.
                    const ren = ops.find((o) => o.kind === 'Model' && o.op === 'RenameTable');
                    if (!err && ren && ren.kind === 'Model' && ren.op === 'RenameTable') setSelected(`${ren.new_name.schema}.${ren.new_name.name}`);
                    setJustAdded(undefined);
                    return err;
                  }}
                  onClose={() => setSelected(undefined)}
                  onDelete={() => selected && askDeleteTable(selected)}
                  onRename={(to) => renameTable(selected!, to)}
                  onGo={(k) => goTo({ table: k, label: k })}
                  issues={view.issues.filter((i) => i.object === selected || i.object?.startsWith(`${selected}.`))}
                  usages={usagesOf(selected!)}
                  diagram={diagramPath === MAIN_DIAGRAM ? undefined : {
                    name: diagram?.diagram ?? '',
                    entity: diagram?.entities.find((e) => e.ref === selected),
                    onAdd: () => void apply(placeOps(view, selected!, freeSpot(shown.map((x) => ({ ...(layout.get(tkey(x)) ?? { x: 0, y: 0 }), ...nodeSize(x) })), nodeSize(selTable), { x: 40, y: 40 }), diagramPath)),
                    onRemove: () => void apply([{ kind: 'Diagram', op: 'RemoveEntities', path: diagramPath, tables: [selected!] }]),
                    onColumns: (columns) => void apply([{ kind: 'Diagram', op: 'SetEntityColumns', path: diagramPath, table: selected!, columns }]),
                  }} />
              )}
            </>
          ) : (
            <EmptyState lang={lang} onLang={changeLang} onCreate={() => setCreating(true)} onOpen={openProject} onImportDbs={importDbs} onClone={git.openClone} error={error}
              recent={recents.map((path) => ({ path, name: basename(path) }))} onReopen={(p) => void tryOpen(() => core.open(p))} onForget={(p) => remember(recents.filter((x) => x !== p))} />
          )}
        </div>
        {view && hasPanel && (
          <TerminalPanel key={view.root} visible={panelOn} dock={side} onDock={moveDock} onHide={() => setPanelHidden(true)} onEmpty={endTerminal} onError={setError} onBusy={setBusy} agents={agents} request={launch} project={view.name}
            review={review.length > 0 && <ReviewList items={review} open={reviewKey} onOpen={showChange}
              onAccept={(targets) => void apply([{ kind: 'Review', op: 'Accept', targets }])} onReject={(targets) => void apply([{ kind: 'Review', op: 'Reject', targets }])} />} />
        )}
        {view && panelOn && (side === 'right'
          ? <Resizer edge="left" className="side" label={tr('Larghezza della colonna destra', 'Right column width')} value={sizes.side} min={340} max={big()} onChange={resize('side')} />
          : <Resizer edge="top" className="term" label={tr('Altezza del terminale', 'Terminal height')} value={sizes.term} min={120} max={Math.round(window.innerHeight * 0.7)} onChange={resize('term')} />)}
        </div>
        <footer className="statusbar">
          {view ? (
            <>
              {error && <span role="alert" style={{ color: 'var(--red)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', maxWidth: '50%' }} title={error}>{error}</span>}
              {notice && !error && <span role="status" className="muted" title={notice} style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap', maxWidth: '50%' }}>{notice}</span>}
              {errors > 0 && <span style={{ color: 'var(--red)' }}>{errors} {errors === 1 ? tr('errore', 'error') : tr('errori', 'errors')}</span>}
              {warnings > 0 && <span style={{ color: 'var(--yellow)' }}>{warnings} {warnings === 1 ? tr('avviso', 'warning') : tr('avvisi', 'warnings')}</span>}
              <span className="spacer" />
              <span className="mono">{tables.length}{tr(' tabelle · ', ' tables · ')}{relations}{tr(' relazioni · ', ' relationships · ')}{view.objects.length}{tr(' altri oggetti', ' other objects')}</span>
              {dialect && <span title={tr('Il database del Progetto, scelto alla creazione', 'The database of the Project, chosen when it was created')}>{dialect.label}</span>}
              <span className="mono faint sb-path" title={view.root}>{view.root}</span>
            </>
          ) : <><span className="faint">{tr('Nessun Progetto aperto', 'No Project open')}</span><span className="spacer" /></>}
          {update.badge}
        </footer>

        {ddl !== null && <DdlDialog script={ddl} database={dialect?.label ?? ''} onClose={() => setDdl(null)} />}
        {pending?.mode === 'dialog' && (
          <ImportDialog source={pending.source} state={pending.review} conflicts={importConflicts} busy={importing || converting}
            onSource={editSource} onChange={(review) => setPending({ ...pending, review })} onDialect={setDialect} style={nameStyle} onStyle={changeStyle} onImport={doImport} onClose={() => setPending(null)} />
        )}
        {cloned && <DbsPickDialog root={cloned.root} files={cloned.files} busy={!!loading} onImport={(f) => void importCloned(f)} onClose={() => setCloned(null)} />}
        {imported && <ImportReportDialog result={imported} onClose={() => setImported(null)} />}
        {git.dialogs}
        {confirm && <ConfirmDialog {...confirm} onClose={() => { confirm.onCancel?.(); setConfirm(null); }} />}
        {prompt && <PromptDialog {...prompt} />}
        {agentsOpen && view && <AgentsDialog onClose={() => setAgentsOpen(false)} onChanged={(s) => setAgents(s.agents)}
          onLinked={(list) => {
            if (!list.length) return;
            // The connected agent starts on the right, in the Project folder.
            moveDock('right');
            startAgents(list.map((a) => ({ title: a.name, launch: a.launch })));
          }} />}
        {reading && env?.datasource && <TableRowsDialog id={env.datasource} schema={parseKey(reading, tables).schema} name={parseKey(reading, tables).name} onClose={() => setReading(undefined)} />}
        {creating && <NewProjectDialog dialects={dialects} onCreate={(d) => void createProject(d)} onClose={() => setCreating(false)} />}
        {dsDialog === 'config' && ds && view && <DatasourceDialog view={ds} dialects={dialects} project={view.dialect} onChange={setDs} onEnvironments={() => setDsDialog('envs')} onClose={() => setDsDialog(undefined)} />}
        {dsDialog === 'envs' && ds && view && <EnvironmentsDialog view={ds} project={view.dialect} onChange={(v, renamed) => { setDs(v); if (env && renamed[env.name]) chooseEnv(renamed[env.name]); }} onDatasources={() => setDsDialog('config')} onClose={() => setDsDialog(undefined)} />}
        {dsDialog && dsDialog !== 'config' && dsDialog !== 'envs' && view && dialect && env?.datasource && (() => {
          const bySchema = dialect.capabilities.schemas;
          const close = () => { setDsDialog(undefined); void core.dsList().then(setDs, () => {}); };
          if (dsDialog === 'choose') return <SyncChoiceDialog env={env?.name} schemas={bySchema} onChoose={(w) => { setWay(w); setSchemas([]); setDsDialog(bySchema ? 'pick' : w); }} onClose={() => setDsDialog(undefined)} />;
          if (dsDialog === 'pick') return <SchemaPickDialog id={env.datasource} title={way === 'sync' ? tr('Importa nel Progetto dal database', 'Import into the Project from the database') : tr('Importa nel database dal Progetto', 'Import into the database from the Project')} onPick={(s) => { setSchemas(s); setDsDialog(way); }} onClose={() => setDsDialog(undefined)} />;
          if (dsDialog === 'sync') return <SyncDialog id={env.datasource} dialect={dialect} schemas={schemas} project={view.name} onClose={close} onImported={done} />;
          if (dsDialog === 'apply') return <ApplyDialog id={env.datasource} dialect={dialect} schemas={schemas} onClose={close} onImported={done} onNotice={setNotice} />;
          return <DiffDialog id={env.datasource} dialect={dialect} onClose={close} />;
        })()}
        {update.ui}
        {searching && view && <QuickSearch tables={view.tables} onPick={goTo} onClose={() => setSearching(false)} />}
      </div>
    </ReactFlowProvider>
  );
}
