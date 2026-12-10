import { useState, type CSSProperties, type ReactNode } from 'react';
import { Braces, ChevronDown, ChevronRight, Eye, FunctionSquare, LayoutGrid, List, Network, Pencil, Plus, Search, Table2, Trash2, TriangleAlert, X } from 'lucide-react';
import type { ProjectView } from '../api/bindings';
import { diagramList, MAIN_DIAGRAM, schemasOf, tkey } from '../lib/model';
import { Resizer } from './ui';

interface Props {
  view: ProjectView;
  selected?: string;
  /** Tables with errors in their file. */
  bad: Set<string>;
  onSelect: (key: string) => void;
  onAddTable: (schema: string) => void;
  diagram: string;
  onDiagram: (path: string) => void;
  onNewDiagram: () => void;
  onRenameDiagram: (path: string) => void;
  onDeleteDiagram: (path: string) => void;
  /** Height of the Diagrammi section when both sections are open. */
  diagramsHeight: number;
  onDiagramsHeight: (h: number) => void;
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

function Group({ label, count, indent, children, open: initial = false, force = false, action, actionLabel }: { label: string; count: number; indent: number; children?: ReactNode; open?: boolean; force?: boolean; action?: () => void; actionLabel?: string }) {
  const [userOpen, setOpen] = useState(initial);
  const open = force || userOpen; // searching forces groups open
  return (
    <>
      <div style={{ display: 'flex', alignItems: 'center' }}>
        <button className="tree-row" style={{ paddingLeft: indent, flex: 1 }} onClick={() => setOpen(!open)} aria-expanded={open}>
          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          <span className="grow">{label}</span><span className="mono faint" style={{ fontSize: 11 }}>{count}</span>
        </button>
        {action && <button className="icon-btn" style={{ width: 18, height: 18, marginRight: 6 }} aria-label={actionLabel} title={actionLabel} onClick={action}><Plus size={12} /></button>}
      </div>
      {open && children}
    </>
  );
}

const KINDS: [string, string, ReactNode][] = [['view', 'Viste', <Eye size={13} />], ['function', 'Funzioni', <FunctionSquare size={13} />], ['type', 'Tipi', <List size={13} />], ['sequence', 'Sequenze', <Braces size={13} />]];

function Diagrams({ view, diagram, onDiagram, onRenameDiagram, onDeleteDiagram }: Pick<Props, 'view' | 'diagram' | 'onDiagram' | 'onRenameDiagram' | 'onDeleteDiagram'>) {
  const list = diagramList(view);
  return (
    <div className="tree">
      {list.map((d, i) => {
        const header = d.folder && d.folder !== list[i - 1]?.folder ? <div className="faint" style={{ padding: '4px 8px 2px', fontSize: 11 }}>{d.folder}/</div> : null;
        const main = d.path === MAIN_DIAGRAM;
        return (
          <div key={d.path}>
            {header}
            <div className={`tree-row${d.path === diagram ? ' on' : ''}`} style={{ paddingLeft: d.folder ? 20 : 8, display: 'flex' }}>
              <button className="grow" style={{ all: 'unset', display: 'flex', alignItems: 'center', gap: 6, cursor: 'pointer', flex: 1, minWidth: 0 }} aria-current={d.path === diagram} onClick={() => onDiagram(d.path)}>
                {main ? <LayoutGrid size={13} /> : <Network size={13} />}<span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{d.name}</span>
              </button>
              {!main && (
                <span className="row-actions" style={{ display: 'flex', gap: 2 }}>
                  <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label={`Rinomina ${d.name}`} onClick={() => onRenameDiagram(d.path)}><Pencil size={11} /></button>
                  <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label={`Elimina ${d.name}`} onClick={() => onDeleteDiagram(d.path)}><Trash2 size={11} /></button>
                </span>
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}

export function Sidebar({ view, selected, bad, onSelect, onAddTable, diagramsHeight, onDiagramsHeight, ...diagrams }: Props) {
  const [q, setQ] = useState('');
  const [folded, setFolded] = useState(loadFolded);
  const toggle = (k: string) => setFolded((f) => { const n = f.includes(k) ? f.filter((x) => x !== k) : [...f, k]; saveFolded(n); return n; });
  const diagOpen = !folded.includes('diagrams'), schemaOpen = !folded.includes('schema');
  const match = (s: string) => s.toLowerCase().includes(q.toLowerCase());
  const schemas = schemasOf(view);
  const anyMatch = view.tables.some((t) => match(t.name.name)) || view.objects.some((o) => o.name && match(o.name.name));
  return (
    <aside className="sidebar">
      <Section as="nav" label="Diagrammi" open={diagOpen} onToggle={() => toggle('diagrams')}
        style={diagOpen ? (schemaOpen ? { height: diagramsHeight } : { flex: 1 }) : undefined}
        action={<button className="icon-btn" style={{ width: 18, height: 18 }} aria-label="Nuovo diagramma" title="Nuovo diagramma" onClick={diagrams.onNewDiagram}><Plus size={12} /></button>}>
        <Diagrams view={view} {...diagrams} />
      </Section>
      {diagOpen && schemaOpen && (
        <Resizer edge="bottom" label="Altezza dei diagrammi" value={diagramsHeight} min={60} max={Math.round(window.innerHeight * 0.7)} onChange={onDiagramsHeight} />
      )}
      <Section label="Schema SQL" open={schemaOpen} onToggle={() => toggle('schema')} style={schemaOpen ? { flex: 1 } : undefined}>
      <div className="search">
        <label><Search size={13} /><input placeholder="Cerca oggetti…" aria-label="Cerca oggetti" value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => e.key === 'Escape' && setQ('')} />
          {q && <button className="icon-btn" style={{ width: 18, height: 18 }} aria-label="Cancella ricerca" onClick={() => setQ('')}><X size={12} /></button>}</label>
      </div>
      <div className="tree">
        {q && !anyMatch && <div className="faint" style={{ padding: '4px 8px' }}>Nessun risultato per “{q}”</div>}
        {schemas.map((s) => {
          const tables = view.tables.filter((t) => t.name.schema === s && match(t.name.name));
          const objects = view.objects.filter((o) => o.name?.schema === s && match(o.name.name));
          if (q && !tables.length && !objects.length) return null;
          return (
            <Group key={s} label={s} count={tables.length} indent={8} open={s === schemas[0] || schemas.length < 4} force={!!q}>
              <Group label="Tabelle" count={tables.length} indent={24} open force={!!q} action={() => onAddTable(s)} actionLabel={`Nuova tabella in ${s}`}>
                {tables.map((t) => {
                  const k = tkey(t);
                  return (
                    <button key={k} className={`tree-row${k === selected ? ' on' : ''}`} style={{ paddingLeft: 42 }} onClick={() => onSelect(k)}>
                      <Table2 size={13} /><span className="grow mono">{t.name.name}</span>
                      {bad.has(k) && <TriangleAlert size={12} color="var(--red)" aria-label="Errori" />}
                    </button>
                  );
                })}
              </Group>
              {KINDS.map(([kind, label, icon]) => {
                const list = objects.filter((o) => o.kind === kind);
                if (!list.length) return null;
                return (
                  <Group key={kind} label={label} count={list.length} indent={24} force={!!q}>
                    {list.map((o) => <div key={`${kind}:${o.name!.name}`} className="tree-row" style={{ paddingLeft: 42 }} title={o.file ?? undefined}>{icon}<span className="grow mono">{o.name!.name}</span></div>)}
                  </Group>
                );
              })}
            </Group>
          );
        })}
      </div>
      </Section>
    </aside>
  );
}
