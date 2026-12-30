import { Fragment, useState, type CSSProperties, type ReactNode } from 'react';
import { Braces, Check, ChevronDown, ChevronRight, Eye, FolderOutput, FolderPlus, FunctionSquare, LayoutGrid, List, Network, Pencil, Plus, Search, Table2, Trash2, TriangleAlert, X } from 'lucide-react';
import type { ProjectView } from '../api/bindings';
import { startDrag, startTableDrag } from '../lib/tableDrag';
import { diagramList, MAIN_DIAGRAM, schemaColor, schemasOf, tkey } from '../lib/model';
import { ContextMenu, Menu, Resizer } from './ui';
import { tr } from '../lib/lang';
import { hasSchemas } from '../lib/names';

interface Props {
  view: ProjectView;
  selected?: string;
  /** Tables with errors in their file. */
  bad: Set<string>;
  onSelect: (key: string) => void;
  onAddTable: (schema: string) => void;
  diagram: string;
  onDiagram: (path: string) => void;
  /** `folder`: where it goes (none = the root). */
  onNewDiagram: (folder?: string) => void;
  /** Moves a diagram to a folder ('' = the root), dropped there. */
  /** A folder exists once it holds a diagram: asks its name, then the first diagram. */
  onNewFolder: () => void;
  onMoveDiagram: (path: string, folder: string) => void;
  /** Renames a folder of diagrams, or ('' as the new name) empties it into the root. */
  onMoveFolder: (folder: string, to: string | null) => void;
  onRenameDiagram: (path: string) => void;
  onDeleteDiagram: (path: string) => void;
  /** Height of the Diagrammi section when both sections are open. */
  diagramsHeight: number;
  onDiagramsHeight: (h: number) => void;
  /** "Per iniziare" checklist; a step that is not done and has `go` is a button. */
  steps?: { label: string; done: boolean; go?: () => void }[];
}

/** Collapsed sections, remembered on this machine. */
const loadFolded = (): string[] => { try { return JSON.parse(localStorage.getItem('sidebarFolded') ?? '[]'); } catch { return []; } };
const saveFolded = (v: string[]) => { try { localStorage.setItem('sidebarFolded', JSON.stringify(v)); } catch { /* storage unavailable */ } };

/** A sidebar section: header (fold toggle + action) stays put, only the body scrolls. */
function Section({ label, open, onToggle, action, style, as: Tag = 'section', children }: {
  label: string; open: boolean; onToggle: () => void; action?: ReactNode; style?: CSSProperties; as?: 'section' | 'nav'; children: ReactNode;
}) {
  return (
    <Tag aria-label={label} className={`side-sec${open ? ' open' : ''}`} style={style}>
      <div className="section-h">
        <button className="sec-toggle" aria-expanded={open} onClick={onToggle}>{open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}{label}</button>
        {action}
      </div>
      {open && children}
    </Tag>
  );
}

function Group({ label, count, indent, children, open: initial = false, force = false, action, actionLabel, dot }: { label: string; count: number; indent: number; dot?: string; children?: ReactNode; open?: boolean; force?: boolean; action?: () => void; actionLabel?: string }) {
  const [userOpen, setOpen] = useState(initial);
  const open = force || userOpen; // searching forces groups open
  return (
    <>
      <div className="grp-h" style={{ display: 'flex', alignItems: 'center' }}>
        <button className="tree-row" style={{ paddingLeft: indent, flex: 1 }} onClick={() => setOpen(!open)} aria-expanded={open}>
          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          {dot && <span className="schema-dot" style={{ background: dot }} aria-hidden />}<span className="grow">{label}</span><span className="mono faint" style={{ fontSize: 11 }}>{count}</span>
        </button>
        {action && <button className="icon-btn hover-act" style={{ width: 18, height: 18, marginRight: 6 }} aria-label={actionLabel} title={actionLabel} onClick={action}><Plus size={12} /></button>}
      </div>
      {open && children}
    </>
  );
}

const KINDS = (): [string, string, ReactNode][] => [['view', tr('Viste', 'Views'), <Eye size={13} />], ['function', tr('Funzioni', 'Functions'), <FunctionSquare size={13} />], ['type', tr('Tipi', 'Types'), <List size={13} />], ['sequence', tr('Sequenze', 'Sequences'), <Braces size={13} />]];

function Diagrams({ view, diagram, onDiagram, onNewDiagram, onMoveDiagram, onMoveFolder, onRenameDiagram, onDeleteDiagram }: Pick<Props, 'view' | 'diagram' | 'onDiagram' | 'onNewDiagram' | 'onMoveDiagram' | 'onMoveFolder' | 'onRenameDiagram' | 'onDeleteDiagram'>) {
  // Consecutive diagrams of one folder (the list is sorted by folder). The whole list is the drop zone of the root, each folder group its own.
  const groups: { folder: string; items: ReturnType<typeof diagramList> }[] = [];
  for (const d of diagramList(view)) {
    if (groups.at(-1)?.folder === d.folder) groups.at(-1)!.items.push(d);
    else groups.push({ folder: d.folder, items: [d] });
  }
  const [ctx, setCtx] = useState<{ x: number; y: number; folder: string }>();
  return (
    <div className="tree" data-drop-folder="" style={{ minHeight: 40 }}>
      {ctx && <ContextMenu x={ctx.x} y={ctx.y} label={tr('Cartella {0}', 'Folder {0}', ctx.folder)} onClose={() => setCtx(undefined)} items={[
        { label: <><Plus size={13} />{tr('Nuovo diagramma qui', 'New diagram here')}</>, onClick: () => onNewDiagram(ctx.folder) },
        { label: <><Pencil size={13} />{tr('Rinomina cartella…', 'Rename folder…')}</>, onClick: () => onMoveFolder(ctx.folder, null) },
        { label: <><FolderOutput size={13} />{tr('Sposta nella radice', 'Move to the root')}</>, onClick: () => onMoveFolder(ctx.folder, '') },
      ]} />}
      {groups.map((g) => (
        <div key={g.folder} data-drop-folder={g.folder}>
          {g.folder && (
            <div className="faint grp-h" style={{ padding: '4px 8px 2px', fontSize: 11, display: 'flex', alignItems: 'center' }}
              onContextMenu={(e) => { e.preventDefault(); setCtx({ x: e.clientX, y: e.clientY, folder: g.folder }); }}>
              <span className="grow">{g.folder}/</span>
              <button className="icon-btn hover-act" style={{ width: 16, height: 16 }} aria-label={tr('Nuovo diagramma in {0}', 'New diagram in {0}', g.folder)} title={tr('Nuovo diagramma in {0}/', 'New diagram in {0}/', g.folder)} onClick={() => onNewDiagram(g.folder)}><Plus size={11} /></button>
            </div>
          )}
          {g.items.map((d) => {
            const main = d.path === MAIN_DIAGRAM;
            return (
              <div key={d.path} className={`tree-row${d.path === diagram ? ' on' : ''}`} style={{ paddingLeft: d.folder ? 20 : 8, display: 'flex' }}
                title={main ? undefined : tr('Trascinalo su una cartella per spostarlo', 'Drag it onto a folder to move it')}
                onPointerDown={main ? undefined : (e) => { if (!(e.target as HTMLElement).closest('.row-actions')) startDrag(e, d.name, '[data-drop-folder]', (zone) => { if (zone) onMoveDiagram(d.path, (zone as HTMLElement).dataset.dropFolder ?? ''); }); }}>
                <button className="grow" style={{ all: 'unset', display: 'flex', alignItems: 'center', gap: 6, cursor: 'pointer', flex: 1, minWidth: 0 }} aria-current={d.path === diagram} onClick={() => onDiagram(d.path)}>
                  {main ? <LayoutGrid size={13} /> : <Network size={13} />}<span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{d.name}</span>
                </button>
                {!main && (
                  <span className="row-actions" style={{ display: 'flex', gap: 2 }}>
                    <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label={tr('Rinomina {0}', 'Rename {0}', d.name)} onClick={() => onRenameDiagram(d.path)}><Pencil size={11} /></button>
                    <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label={tr('Elimina {0}', 'Delete {0}', d.name)} onClick={() => onDeleteDiagram(d.path)}><Trash2 size={11} /></button>
                  </span>
                )}
              </div>
            );
          })}
        </div>
      ))}
    </div>
  );
}

export function Sidebar({ view, selected, bad, onSelect, onAddTable, diagramsHeight, onDiagramsHeight, steps, ...diagrams }: Props) {
  const [q, setQ] = useState('');
  const [folded, setFolded] = useState(loadFolded);
  const toggle = (k: string) => setFolded((f) => { const n = f.includes(k) ? f.filter((x) => x !== k) : [...f, k]; saveFolded(n); return n; });
  const diagOpen = !folded.includes('diagrams'), schemaOpen = !folded.includes('schema');
  const match = (s: string) => s.toLowerCase().includes(q.toLowerCase());
  const schemas = schemasOf(view);
  const plain = !hasSchemas();
  const anyMatch = view.tables.some((t) => match(t.name.name)) || view.objects.some((o) => o.name && match(o.name.name));
  return (
    <aside className="sidebar">
      <Section as="nav" label={tr('Diagrammi', 'Diagrams')} open={diagOpen} onToggle={() => toggle('diagrams')}
        style={diagOpen ? (schemaOpen ? { height: diagramsHeight } : { flex: 1 }) : undefined}
        action={<Menu align="right" label={tr('Nuovo', 'New')} trigger={(open) => <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label={tr('Nuovo diagramma', 'New diagram')} title={tr('Nuovo diagramma o cartella', 'New diagram or folder')} aria-haspopup="menu" onClick={open}><Plus size={12} /></button>}
          items={[{ label: <><Network size={13} />{tr('Nuovo diagramma', 'New diagram')}</>, onClick: () => diagrams.onNewDiagram('') }, { label: <><FolderPlus size={13} />{tr('Nuova cartella…', 'New folder…')}</>, onClick: diagrams.onNewFolder }]} />}>
        <Diagrams view={view} {...diagrams} />
      </Section>
      {diagOpen && schemaOpen && (
        <Resizer edge="bottom" label={tr('Altezza dei diagrammi', 'Height of the diagrams')} value={diagramsHeight} min={60} max={Math.round(window.innerHeight * 0.7)} onChange={onDiagramsHeight} />
      )}
      <Section label={tr('Schema SQL', 'SQL Schema')} open={schemaOpen} onToggle={() => toggle('schema')} style={schemaOpen ? { flex: 1 } : undefined}>
      <div className="search">
        <label><Search size={13} /><input placeholder={tr('Cerca oggetti…', 'Search objects…')} aria-label={tr('Cerca oggetti', 'Search objects')} value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => e.key === 'Escape' && setQ('')} />
          {q && <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label={tr('Cancella ricerca', 'Clear search')} onClick={() => setQ('')}><X size={12} /></button>}</label>
      </div>
      <div className="tree">
        {q && !anyMatch && <div className="faint" style={{ padding: '4px 8px' }}>{tr('Nessun risultato per “', 'No results for “')}{q}”</div>}
        {schemas.map((s) => {
          const tables = view.tables.filter((t) => t.name.schema === s && match(t.name.name));
          const objects = view.objects.filter((o) => o.name?.schema === s && match(o.name.name));
          if (q && !tables.length && !objects.length) return null;
          const others = (indent: number) => KINDS().map(([kind, label, icon]) => {
            const list = objects.filter((o) => o.kind === kind);
            if (!list.length) return null;
            return (
              <Group key={kind} label={label} count={list.length} indent={indent} force={!!q}>
                {list.map((o) => <div key={`${kind}:${o.name!.name}`} className="tree-row" style={{ paddingLeft: indent + 18 }} title={o.file ?? undefined}>{icon}<span className="grow mono">{o.name!.name}</span></div>)}
              </Group>
            );
          });
          return (
            <Fragment key={s}><Group label={plain ? tr('Tabelle', 'Tables') : s} dot={plain ? undefined : schemaColor(s)} count={tables.length} indent={8} open={s === schemas[0] || schemas.length < 4} force={!!q} action={() => onAddTable(s)} actionLabel={plain ? tr('Nuova tabella', 'New table') : tr('Nuova tabella in {0}', 'New table in {0}', s)}>
              {tables.map((t) => {
                const k = tkey(t);
                return (
                  <button key={k} className={`tree-row${k === selected ? ' on' : ''}`} style={{ paddingLeft: 26 }} onClick={() => onSelect(k)}
                    title={tr('Trascinala nel diagramma per aggiungerla o spostarla', 'Drag it into the diagram to add or move it')}
                    onPointerDown={(e) => startTableDrag(e, k, t.name.name)}>
                    <Table2 size={13} /><span className="grow mono">{t.name.name}</span>
                    {bad.has(k) && <TriangleAlert size={12} color="var(--red)" aria-label={tr('Errori', 'Errors')} />}
                  </button>
                );
              })}
              {!plain && others(24)}
            </Group>{plain && others(8)}</Fragment>
          );
        })}
      </div>
      </Section>
      {steps && <Checklist steps={steps} />}
    </aside>
  );
}

const HIDE_KEY = 'onboardingHidden';
/** First steps for people new to the app. Goes away when everything is done, or when dismissed (remembered on this machine). */
function Checklist({ steps }: { steps: NonNullable<Props['steps']> }) {
  const [hidden, setHidden] = useState(() => { try { return localStorage.getItem(HIDE_KEY) === '1'; } catch { return false; } });
  const [open, setOpen] = useState(false);
  const done = steps.filter((s) => s.done).length;
  if (hidden || done === steps.length) return null;
  if (!open) return (
    <section className="checklist folded" aria-label={tr('Per iniziare', 'Getting started')}>
      <button className="checklist-t" aria-expanded={false} onClick={() => setOpen(true)}>{tr('Per iniziare', 'Getting started')}<span className="spacer" />{done}{tr(' di ', ' of ')}{steps.length}<ChevronRight size={13} /></button>
    </section>
  );
  return (
    <section className="checklist" aria-label={tr('Per iniziare', 'Getting started')}>
      <div className="checklist-h"><button className="checklist-t" aria-expanded onClick={() => setOpen(false)}><b>{tr('Per iniziare · ', 'Getting started · ')}{done}{tr(' di ', ' of ')}{steps.length}</b><ChevronDown size={13} /></button>
        <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label={tr('Nascondi Per iniziare', 'Hide Getting started')} title={tr('Non mostrare più', 'Don\'t show again')} onClick={() => { setHidden(true); try { localStorage.setItem(HIDE_KEY, '1'); } catch { /* storage unavailable */ } }}><X size={12} /></button></div>
      <div className="checklist-bar"><div style={{ width: `${(done / steps.length) * 100}%` }} /></div>
      {steps.map((st) => (
        <button key={st.label} className={`checklist-step${st.done ? ' done' : ''}`} disabled={st.done || !st.go} onClick={st.go}>
          <span className="checklist-dot">{st.done && <Check size={10} />}</span>{st.label}
        </button>
      ))}
    </section>
  );
}
