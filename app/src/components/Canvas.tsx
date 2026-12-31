import { createContext, memo, useCallback, useContext, useEffect, useImperativeHandle, useMemo, useRef, useState } from 'react';
import {
  Background, BackgroundVariant, BaseEdge, EdgeLabelRenderer, Handle, MiniMap, Position, ReactFlow, getNodesBounds, getSmoothStepPath, getViewportForBounds, useReactFlow, useStore, useStoreApi,
  type Edge, type EdgeProps, type FinalConnectionState, type Node, type NodeChange, type NodeProps,
} from '@xyflow/react';
import '@xyflow/react/dist/style.css';
import { Eye, Group, KeyRound, LayoutTemplate, Link2, Maximize, Minus, Plus, Sparkles, StickyNote, Table2, X } from 'lucide-react';
import { toJpeg, toPng, toSvg } from 'html-to-image';
import { fromBase64, jpegPdf, toBase64 } from '../lib/pdf';
import type { Diagram, ForeignKey, Op, Show, Table } from '../api/bindings';
import { areaBox, fkColumns, flagsOf, MAIN_DIAGRAM, nodeSize, parseKey, pkColumns, qkey, refColumns, relatedTables, schemaColor, tkey, visibleColumns, type Pos } from '../lib/model';
import { ContextMenu, Menu, type MenuItem } from './ui';
import { cardinality, cardinalityLock, optional, type Cardinality, type LinkKind } from '../lib/links';
import { looksLikeDdl } from '../lib/importing';
import { DROP_TABLE, type DropTable } from '../lib/tableDrag';
import type { Mark } from '../lib/review';
import { FAR_ZOOM, nameWidth, sketchAll, zoomStep, type Sketch, type SketchItem } from '../lib/sketch';
import { tr, useLang } from '../lib/lang';

export type TableData = { table: Table; cols: string[]; selected: boolean; hl: Set<string>; bad: boolean; /** Changes to review. */ mark?: Mark; /** The one under review now. */ at?: boolean; /** An agent is reading it. */ reading?: boolean; ghost?: 'new' | 'conflict' };
type AreaData = { name: string; color: string; onRename: () => void; onColor: (c: string) => void; onDelete: () => void };
type NoteData = { text: string; color?: string; onEdit: (text: string) => void; onColor: (c: string) => void; onDelete: () => void };

const AREA_COLORS = ['#8b9bff', '#4fc48d', '#e6b656', '#f2656f', '#6fc6de', '#beb7a4'];
export type FkData = { fk: ForeignKey; from: string; to: string; toCols: string[]; hovered: boolean; active: boolean; card: Cardinality; opt: boolean };

const ACTION: Record<ForeignKey['on_delete'], string> = { NoAction: 'NO ACTION', Restrict: 'RESTRICT', Cascade: 'CASCADE', SetNull: 'SET NULL', SetDefault: 'SET DEFAULT' };

/** How to draw the tables when the diagram is zoomed out (lib/sketch.ts); null when the rows are readable, or in an image export. */
const Sketches = createContext<{ zoom: number; of: Map<string, Sketch> } | null>(null);

function SketchProvider({ items, off, children }: { items: SketchItem[]; off: boolean; children: React.ReactNode }) {
  const store = useStoreApi();
  const step = useStore((s) => zoomStep(s.transform[2]));
  // Once the zoom has been still for a moment the sketch is redrawn for its exact value.
  const [still, setStill] = useState<number>();
  useEffect(() => {
    let timer: number | undefined, last = store.getState().transform[2];
    const stop = store.subscribe((s) => {
      const z = s.transform[2];
      if (z === last) return;
      last = z;
      window.clearTimeout(timer);
      timer = window.setTimeout(() => setStill(z), 160);
    });
    return () => { stop(); window.clearTimeout(timer); };
  }, [store]);
  const zoom = off || step === null ? null : still !== undefined && zoomStep(still) === step ? still : step;
  const value = useMemo(() => (zoom === null ? null : { zoom, of: sketchAll(items, zoom, nameWidth) }), [items, zoom]);
  return <Sketches.Provider value={value}>{children}</Sketches.Provider>;
}

/** The rows of a table. Zoomed out they render empty: same size, handles kept for the edges. */
const Rows = memo(({ t, cols, hl, touched, lite }: { t: Table; cols: string[]; hl: Set<string>; touched?: Set<string>; lite: boolean }) => {
  const fk = new Set(fkColumns(t));
  const pk = new Set(pkColumns(t));
  return t.columns.filter((c) => cols.includes(c.name)).map((c) => (
    <div key={c.name} className={`trow${hl.has(c.name) ? ' hl' : ''}${touched?.has(c.name) ? ' touched' : ''}`}>
      <Handle type="target" position={Position.Left} id={`${c.name}-l`} />
      <Handle type="source" position={Position.Left} id={`${c.name}-ls`} />
      <Handle type="target" position={Position.Right} id={`${c.name}-r`} />
      <Handle type="source" position={Position.Right} id={`${c.name}-rs`} />
      {!lite && <>
      {pk.has(c.name) ? <KeyRound size={11} className="pk" /> : fk.has(c.name) ? <Link2 size={11} className="muted" /> : <span />}
      <span>{c.name}</span>
      <span style={{ display: 'flex', gap: 2 }}>{flagsOf(t, c.name).map((f) => <span key={f} className="flag">{f}</span>)}</span>
      <span className="t">{c.data_type}</span>
      </>}
    </div>
  ));
});

export const TableNode = memo(({ id, data }: NodeProps<Node<TableData>>) => {
  useLang();
  const { table: t } = data;
  const far = useContext(Sketches);
  const sk = far?.of.get(id);
  const n = t.columns.length;
  return (<>
    {data.mark && !far && <span className={`tmark ${data.mark.kind}`}>{data.mark.label}</span>}
    {data.reading && !data.mark && !far && <span className="tmark">{tr('In lettura', 'Being read')}</span>}
    <div className={`tnode${data.mark ? ` m-${data.mark.kind}` : ''}${data.at ? ' at' : ''}${data.reading ? ' reading' : ''}${data.selected ? ' sel' : ''}${data.bad ? ' bad' : ''}${data.ghost ? ` ghost ${data.ghost}` : ''}${far ? ` sk${far.zoom < FAR_ZOOM ? ' far' : ''}${data.hl.size ? ' linked' : ''}` : ''}`}
      style={{ '--sc': schemaColor(t.name.schema), ...(far && { '--px': `${1 / far.zoom}px` }) } as React.CSSProperties}>
      <div className="tnode-h"><Table2 size={13} className="muted" />{t.name.name}</div>
      <Rows t={t} cols={data.cols} hl={data.hl} touched={data.mark?.cols} lite={!!far} />
      {far && sk && (
        <div className={`sk-in${sk.over ? ' over' : ''}${sk.hidden ? ' hid' : ''}`} style={{ transform: `translate(-50%, -50%) scale(${1 / far.zoom})`, marginTop: sk.dy / far.zoom }}>
          {sk.tile && <span className="sk-tile"><Table2 size={11} /></span>}
          <span className="sk-name" style={{ fontSize: sk.size }}>
            {sk.lines.map((l, i) => <span key={i}>{l.split(/(_+)/).map((p, j) => (p.startsWith('_') ? <i key={j}>{p}</i> : p))}</span>)}
          </span>
          {sk.count && <span className="sk-count">{n} {n === 1 ? tr('colonna', 'column') : tr('colonne', 'columns')}</span>}
        </div>
      )}
      {far && data.mark && <span className="sk-ai" title={tr('Da rivedere: {0}', 'To review: {0}', data.mark.label)} />}
    </div>
  </>);
});

export function FkEdge({ id, sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition, data }: EdgeProps<Edge<FkData>>) {
  const [path, lx, ly] = getSmoothStepPath({ sourceX, sourceY, targetX, targetY, sourcePosition, targetPosition, borderRadius: 14, offset: 20 });
  const on = data!.hovered || data!.active;
  const far = useContext(Sketches); // zoomed out: thin lines of constant width, without the ends
  return (
    <>
      {/* Parent end: exactly one, or zero-or-one when the FK accepts NULL; child end: many, or one for 1:1. */}
      <BaseEdge id={id} path={path} markerStart={far ? undefined : `url(#crow-${data!.opt ? 'zero-one' : 'one'}${on ? '-on' : ''})`} markerEnd={far ? undefined : `url(#crow-${data!.card === '1:1' ? 'one' : 'many'}${on ? '-on' : ''})`}
        style={{ stroke: on ? 'var(--accent)' : far ? 'color-mix(in srgb, var(--line) 72%, var(--bg))' : 'var(--line)', strokeWidth: far ? (on ? 2 : 1) / far.zoom : on ? 2 : 1.25 }} interactionWidth={far ? 8 / far.zoom : 14} />
      {data!.hovered && (
        <EdgeLabelRenderer>
          <div className="edge-tip" style={{ transform: `translate(-50%, -120%) translate(${lx}px,${ly}px)` }}>
            <div><b>{data!.from} → {data!.to}</b><span className="card">{data!.card}</span>{data!.opt && <span className="card">{tr('opzionale', 'optional')}</span>}</div>
            <div className="muted" style={{ marginTop: 4 }}>{data!.fk.columns.join(',')} → {data!.toCols.join(',')}</div>
            <div className="faint" style={{ marginTop: 3, fontFamily: 'var(--sans)' }}>{data!.fk.name} · ON DELETE {ACTION[data!.fk.on_delete]}</div>
          </div>
        </EdgeLabelRenderer>
      )}
    </>
  );
}

const AreaNode = memo(({ data, width, height }: NodeProps<Node<AreaData>>) => (
  <div className="area" style={{ width, height, borderColor: data.color, background: `color-mix(in srgb, ${data.color} 7%, transparent)` }} />
));

/** The area's name, above the tables (the box itself stays behind them and takes no clicks). */
const AreaLabelNode = memo(({ data }: NodeProps<Node<AreaData>>) => {
  useLang();
  return (
    <div>
      <Menu trigger={(open) => <button className="area-label" style={{ color: data.color }} onClick={open} aria-label={`Area ${data.name}`}><Group size={12} />{data.name}</button>}
        items={[
          { label: tr('Rinomina…', 'Rename…'), onClick: data.onRename },
          ...AREA_COLORS.map((c) => ({ label: <span style={{ display: 'flex', gap: 8, alignItems: 'center' }}><span style={{ width: 10, height: 10, borderRadius: 3, background: c }} />{tr('Colore ', 'Color ')}{c}</span>, onClick: () => data.onColor(c) })),
          { label: tr('Elimina area', 'Delete area'), onClick: data.onDelete, danger: true },
        ]} />
    </div>
  );
});

const NoteNode = memo(({ data }: NodeProps<Node<NoteData>>) => {
  useLang();
  const [editing, setEditing] = useState(false);
  const [text, setText] = useState(data.text);
  const save = () => { setEditing(false); if (text.trim() && text !== data.text) data.onEdit(text.trim()); };
  return (
    <div className="note" style={data.color ? { borderColor: data.color } : undefined} onDoubleClick={() => { setText(data.text); setEditing(true); }}>
      {editing ? (
        <textarea className="nodrag" aria-label={tr('Testo della nota', 'Note text')} autoFocus value={text} onChange={(e) => setText(e.target.value)} onBlur={save}
          onKeyDown={(e) => { if (e.key === 'Escape') { setText(data.text); setEditing(false); } if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) save(); }} />
      ) : <div className="note-text">{data.text}</div>}
      <button className="icon-btn note-x nodrag" aria-label={tr('Elimina nota', 'Delete note')} onClick={data.onDelete}><X size={11} /></button>
    </div>
  );
});

/** Crow's-foot, one and zero-or-one ends of the FK edges (`-on` variants when the edge is active). */
export function CrowMarkers() {
  return (
    <svg width="0" height="0" style={{ position: 'absolute' }} aria-hidden>
      <defs>
        {(['', '-on'] as const).map((v) => (
          <g key={v}>
            <marker id={`crow-many${v}`} viewBox="0 0 16 12" refX="16" refY="6" markerWidth="16" markerHeight="12" markerUnits="userSpaceOnUse" orient="auto-start-reverse">
              <path d="M4 6 L16 0 M4 6 L16 12 M0 0 V12" stroke={v ? 'var(--accent)' : 'var(--line)'} fill="none" strokeWidth={v ? 2 : 1.25} />
            </marker>
            <marker id={`crow-one${v}`} viewBox="0 0 12 12" refX="12" refY="6" markerWidth="12" markerHeight="12" markerUnits="userSpaceOnUse" orient="auto-start-reverse">
              <path d="M4 0 V12 M8 0 V12" stroke={v ? 'var(--accent)' : 'var(--line)'} fill="none" strokeWidth={v ? 2 : 1.25} />
            </marker>
            <marker id={`crow-zero-one${v}`} viewBox="0 0 18 12" refX="18" refY="6" markerWidth="18" markerHeight="12" markerUnits="userSpaceOnUse" orient="auto-start-reverse">
              <circle cx="5" cy="6" r="3.5" stroke={v ? 'var(--accent)' : 'var(--line)'} fill="var(--bg)" strokeWidth={v ? 2 : 1.25} />
              <path d="M13 0 V12" stroke={v ? 'var(--accent)' : 'var(--line)'} fill="none" strokeWidth={v ? 2 : 1.25} />
            </marker>
          </g>
        ))}
      </defs>
    </svg>
  );
}

const nodeTypes = { table: TableNode, area: AreaNode, areaLabel: AreaLabelNode, note: NoteNode };
const edgeTypes = { fk: FkEdge };

interface Props {
  tables: Table[];
  layout: Map<string, Pos>;
  /** Tables with errors (e.g. invalid file). */
  bad: Set<string>;
  /** Tables with Changes to review. */
  review?: Map<string, Mark>;
  /** Tables an agent is reading now. */
  reading?: ReadonlyMap<string, unknown>;
  /** The table under review now, and the bar that goes through them. */
  reviewAt?: string;
  reviewBar?: React.ReactNode;
  selected?: string;
  onSelect: (key?: string) => void;
  /** Called once when a drag ends; the local position is kept until it settles. */
  onMoved: (key: string, pos: Pos) => Promise<unknown>;
  onAddTable: (at: Pos) => void;
  /** Tables waiting to be imported, drawn dashed (yellow when the name is taken). */
  ghosts?: { layout: Map<string, Pos>; tables: Table[]; conflicts: Set<string> };
  /** DDL pasted on the canvas or dropped as a .sql file, with the point where it landed. */
  onDdl?: (text: string, at: Pos) => void;
  /** The diagram on screen (absent for "Tutte le tabelle" until it is first saved). */
  diagram?: Diagram;
  path: string;
  /** Diagram operations (areas, notes, show mode); the caller creates the diagram if needed. */
  onDiagramOps: (ops: Op[], key?: string) => Promise<unknown>;
  /** Asks for a name (area). */
  onAskName: (title: string, initial: string, done: (name: string) => void) => void;
  /** A column dragged onto a column (or the header, `toCol` absent) of a table, with the Cardinality picked at the drop. */
  onLink: (from: string, fromCol: string, to: string, toCol: string | undefined, kind: LinkKind) => void;
  /** Makes the FK `fk` of table `table` 1:1 or N:1. */
  onCardinality: (table: string, fk: string, want: Cardinality) => void;
  onDropFk: (table: string, fk: string) => void;
  onDeleteTable: (key: string) => void;
  /** Reads rows of a table from the database of the environment. */
  onReadData?: (key: string) => void;
  /** Present when a coding agent is linked: analysis of the diagram, or of one table. */
  onAnalyze?: (table?: string) => void;
  onAutoLayout: () => void;
  /** The finished image: PNG as a data URL, SVG as text. */
  onExport: (image: { png: string } | { svg: string } | { pdf: string }) => void;
  /** Filled with the function that makes the image: the export menu is in the top bar. */
  exporter: React.Ref<(kind: 'png' | 'svg' | 'pdf') => void>;
  /** Centers the view on a table (a quick search result); `n` changes each time. */
  focus?: { key: string; n: number };
  /** Called once the focus is done, so it is not applied again (e.g. when the canvas remounts). */
  onFocused: () => void;
}

/** Below this zoom the tables are unreadable: a bigger diagram opens centred on one table instead of squeezed. */
const MIN_FIT_ZOOM = 0.45;
/** On the minimap a table has the colour of its schema; areas and notes stay in the background. */
const miniColor = (n: Node) => (n.type === 'table' ? `color-mix(in srgb, ${schemaColor((n.data as TableData).table.name.schema)} 55%, var(--panel))` : 'var(--raised)');

/** Zoom out, level, zoom in, fit: the bottom-left corner of the diagram. */
function ZoomControls() {
  const rf = useReactFlow();
  const zoom = useStore((st) => st.transform[2]);
  return (
    <div className="zoom" role="group" aria-label="Zoom">
      <button className="icon-btn" aria-label={tr('Riduci zoom', 'Zoom out')} onClick={() => void rf.zoomOut()}><Minus size={14} /></button>
      <span className="zoom-val">{Math.round(zoom * 100)}%</span>
      <button className="icon-btn" aria-label={tr('Aumenta zoom', 'Zoom in')} onClick={() => void rf.zoomIn()}><Plus size={14} /></button>
      <span className="vsep" style={{ height: 16 }} />
      <button className="icon-btn" aria-label={tr('Adatta alla vista', 'Fit to view')} onClick={() => void rf.fitView({ padding: 0.1 })}><Maximize size={14} /></button>
    </div>
  );
}

const isTyping = (t: EventTarget | null) => t instanceof HTMLElement && (t.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(t.tagName));

export function Canvas({ tables, layout, bad, review, reading, reviewAt, reviewBar, selected, onSelect, onMoved, onAddTable, ghosts, onDdl, diagram, path, onDiagramOps, onAskName, onLink, onCardinality, onDropFk, onDeleteTable, onReadData, onAnalyze, onAutoLayout, onExport, exporter, focus, onFocused }: Props) {
  const show: Show = diagram?.show ?? 'columns';
  const entities = useMemo(() => new Map((diagram?.entities ?? []).map((e) => [e.ref, e])), [diagram]);
  // Tables shift-clicked together, for the diagram they were picked on.
  const [pickedOn, setPickedOn] = useState<{ path: string; keys: string[] }>({ path, keys: [] });
  const picked = useMemo(() => (pickedOn.path === path ? pickedOn.keys : []), [pickedOn, path]);
  const setPicked = (f: string[] | ((p: string[]) => string[])) => setPickedOn({ path, keys: typeof f === 'function' ? f(picked) : f });
  const d = useCallback((op: Record<string, unknown>) => ({ kind: 'Diagram', path, ...op }) as unknown as Op, [path]);
  const [hoverEdge, setHoverEdge] = useState<string>();
  const [ctx, setCtx] = useState<{ x: number; y: number; label: string; items: MenuItem[] }>();
  const closeCtx = useCallback(() => setCtx(undefined), []);
  // Positions while dragging stay local; the core receives only the final one.
  const [dragging, setDragging] = useState<Map<string, Pos>>(new Map());
  const dragRef = useRef(new Map<string, Pos>()); // latest positions, read when the drag ends
  const rf = useReactFlow();
  const addAtCentre = () => {
    const r = document.querySelector('.canvas')!.getBoundingClientRect();
    const p = rf.screenToFlowPosition({ x: r.left + r.width / 2, y: r.top + r.height / 3 });
    onAddTable({ x: Math.round(p.x - 100), y: Math.round(p.y) });
  };

  const flowAt = (x: number, y: number): Pos => { const p = rf.screenToFlowPosition({ x, y }); return { x: Math.round(p.x), y: Math.round(p.y) }; };
  // A table dragged from the sidebar lands where it is dropped (added to the diagram, or moved there).
  useEffect(() => {
    const on = (e: Event) => {
      const { key, x, y } = (e as CustomEvent<DropTable>).detail;
      const p = flowAt(x, y);
      onMoved(key, { x: p.x - 100, y: p.y - 20 });
    };
    window.addEventListener(DROP_TABLE, on);
    return () => window.removeEventListener(DROP_TABLE, on);
  });
  // The wheel scrolls up and down, Shift+wheel left and right; Ctrl+wheel (and a trackpad pinch) is left to the flow: zoom.
  const main = useRef<HTMLElement>(null);
  useEffect(() => {
    const el = main.current;
    if (!el) return;
    const on = (e: WheelEvent) => {
      if (e.ctrlKey) return;
      e.preventDefault();
      e.stopPropagation();
      const v = rf.getViewport();
      void rf.setViewport(e.shiftKey ? { ...v, x: v.x - (e.deltaX || e.deltaY) } : { ...v, x: v.x - e.deltaX, y: v.y - e.deltaY });
    };
    el.addEventListener('wheel', on, { capture: true, passive: false });
    return () => el.removeEventListener('wheel', on, { capture: true });
  }, [rf]);

  const pointer = useRef<{ x: number; y: number }>(undefined); // last mouse position on the canvas
  useEffect(() => {
    if (!onDdl) return;
    const onPaste = (e: ClipboardEvent) => {
      const text = e.clipboardData?.getData('text/plain') ?? '';
      if (isTyping(e.target) || !looksLikeDdl(text)) return;
      e.preventDefault();
      const r = document.querySelector('.canvas')!.getBoundingClientRect();
      const at = pointer.current ?? { x: r.left + r.width / 3, y: r.top + r.height / 4 };
      onDdl(text, flowAt(at.x, at.y));
    };
    window.addEventListener('paste', onPaste);
    return () => window.removeEventListener('paste', onPaste);
  });
  // Each diagram is first shown fitted to its tables (a large auto-layout can sit far from 0,0).
  const fitted = useRef(new Set<string>());
  useEffect(() => {
    if (fitted.current.has(path) || tables.length === 0) return;
    fitted.current.add(path);
    if (focus) return; // arriving to show one table: the focus centers it instead
    requestAnimationFrame(() => {
      const el = main.current;
      const boxes = tables.map((t) => ({ key: tkey(t), p: layout.get(tkey(t)) ?? { x: 0, y: 0 }, s: nodeSize(t) }));
      if (!el || !boxes.length) return void rf.fitView({ padding: 0.08, maxZoom: 1 });
      const x0 = Math.min(...boxes.map((b) => b.p.x)), y0 = Math.min(...boxes.map((b) => b.p.y));
      const x1 = Math.max(...boxes.map((b) => b.p.x + b.s.w)), y1 = Math.max(...boxes.map((b) => b.p.y + b.s.h));
      const { zoom } = getViewportForBounds({ x: x0, y: y0, width: x1 - x0, height: y1 - y0 }, el.clientWidth, el.clientHeight, 0.01, 1, 0.08);
      if (zoom >= MIN_FIT_ZOOM) return void rf.fitView({ padding: 0.08, maxZoom: 1 });
      // Too big to fit legibly: show one table (the one nearest the middle) at a readable size; "Adatta alla vista" fits all.
      // The relations are what one looks for: tables without them do not count, unless there are no others.
      const related = relatedTables(tables);
      const shownFirst = related.size ? boxes.filter((b) => related.has(b.key)) : boxes;
      const cx = (Math.min(...shownFirst.map((b) => b.p.x)) + Math.max(...shownFirst.map((b) => b.p.x + b.s.w))) / 2;
      const cy = (Math.min(...shownFirst.map((b) => b.p.y)) + Math.max(...shownFirst.map((b) => b.p.y + b.s.h))) / 2;
      const near = shownFirst.reduce((a, b) => (Math.hypot(b.p.x + b.s.w / 2 - cx, b.p.y + b.s.h / 2 - cy) < Math.hypot(a.p.x + a.s.w / 2 - cx, a.p.y + a.s.h / 2 - cy) ? b : a));
      void rf.setCenter(near.p.x + near.s.w / 2, near.p.y + near.s.h / 2, { zoom: MIN_FIT_ZOOM });
    });
    // The focus is read once, when the diagram is first shown.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, tables.length, rf]);

  useEffect(() => {
    if (!focus) return;
    const p = layout.get(focus.key), t = tables.find((x) => tkey(x) === focus.key);
    // Cleared only after the animation: a re-render while it runs would cut it short.
    if (p && t) { const s = nodeSize(t); void rf.setCenter(p.x + s.w / 2, p.y + s.h / 2, { zoom: Math.max(rf.getZoom(), 1), duration: 300 }).then(onFocused); }
    else onFocused();
    // Only a new focus request moves the view, not every layout change.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focus]);

  /** The whole diagram as an image: every node is put on screen first (only visible ones render). */
  const [exporting, setExporting] = useState(false);
  const exportImage = async (kind: 'png' | 'svg' | 'pdf') => {
    setExporting(true); // every node, rows included, whatever the zoom
    await new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
    const bounds = getNodesBounds(rf.getNodes());
    const w = Math.min(8000, Math.ceil(bounds.width + 80)), h = Math.min(8000, Math.ceil(bounds.height + 80));
    const vp = getViewportForBounds(bounds, w, h, 0.1, 2, 0.02);
    const el = document.querySelector<HTMLElement>('.react-flow__viewport')!;
    const opts = { backgroundColor: getComputedStyle(document.body).backgroundColor, width: w, height: h, style: { width: `${w}px`, height: `${h}px`, transform: `translate(${vp.x}px, ${vp.y}px) scale(${vp.zoom})` } };
    try {
      if (kind === 'png') onExport({ png: await toPng(el, opts) });
      else if (kind === 'pdf') {
        // A picture on one page the size of the diagram; sharper (2x) while it stays reasonably small.
        const jpeg = fromBase64((await toJpeg(el, { ...opts, quality: 0.92, pixelRatio: w <= 4000 && h <= 4000 ? 2 : 1 })).split(',')[1]);
        onExport({ pdf: toBase64(jpegPdf(jpeg, w, h)) });
      }
      else onExport({ svg: decodeURIComponent((await toSvg(el, opts)).split(',').slice(1).join(',')) });
    } finally {
      setExporting(false);
    }
  };

  useImperativeHandle(exporter, () => (kind) => void exportImage(kind));

  const onDrop = async (e: React.DragEvent) => {
    const f = [...e.dataTransfer.files].find((x) => /\.sql$/i.test(x.name));
    if (!f || !onDdl) return;
    e.preventDefault();
    onDdl(await f.text(), flowAt(e.clientX, e.clientY));
  };

  const { nodes, edges } = useMemo(() => {
    const byKey = new Map(tables.map((t) => [tkey(t), t]));
    const cols = new Map(tables.map((t) => [tkey(t), visibleColumns(t, entities.get(tkey(t)), show)]));
    const sizes = new Map(tables.map((t) => [tkey(t), nodeSize(t, cols.get(tkey(t)))]));
    const pos = (k: string) => dragging.get(k) ?? layout.get(k) ?? { x: 0, y: 0 };
    const hl = new Map<string, Set<string>>();
    const mark = (k: string, cols: string[]) => { if (!hl.has(k)) hl.set(k, new Set()); cols.forEach((c) => hl.get(k)!.add(c)); };
    const edges: Edge<FkData>[] = [];
    for (const t of tables) {
      const from = tkey(t);
      for (const [n, fk] of t.foreign_keys.entries()) {
        const to = qkey(fk.ref_table);
        if (!sizes.has(to)) continue;
        const toCols = refColumns(fk.ref_columns, byKey.get(to));
        // Two keys may have the same name while the Project has that error: with one id for both, React leaves lines behind.
        const again = t.foreign_keys.slice(0, n).filter((x) => x.name === fk.name).length;
        const id = `${from}:${fk.name}${again ? `:${again}` : ''}`;
        const a = pos(to), b = pos(from);
        const self = to === from; // self-reference: loop out of the right side
        const leftToRight = self || a.x + sizes.get(to)!.w / 2 < b.x + sizes.get(from)!.w / 2;
        if (id === hoverEdge) { mark(from, fk.columns); mark(to, toCols); }
        edges.push({
          id, type: 'fk', source: to, target: from,
          sourceHandle: `${toCols[0] ?? ''}-${leftToRight ? 'rs' : 'ls'}`, targetHandle: `${fk.columns[0]}-${self ? 'r' : leftToRight ? 'l' : 'r'}`,
          data: { fk, from, to, toCols, hovered: id === hoverEdge, active: from === selected || to === selected, card: cardinality(t, fk), opt: optional(t, fk) },
        });
      }
    }
    const nodes: Node[] = tables.map((t): Node => {
      const k = tkey(t), s = sizes.get(k)!;
      return {
        id: k, type: 'table', position: pos(k),
        width: s.w, height: s.h, measured: { width: s.w, height: s.h }, // fixed size: minimap and drag need it in a controlled flow
        data: { table: t, cols: cols.get(k)!, selected: k === selected || picked.includes(k), hl: hl.get(k) ?? new Set(), bad: bad.has(k), mark: review?.get(k), at: k === reviewAt, reading: reading?.has(k) } satisfies TableData,
      };
    });
    // Areas behind the tables, notes above them.
    for (const a of diagram?.areas ?? []) {
      const box = areaBox(a, new Map([...byKey.keys()].map((k) => [k, pos(k)])), (k) => sizes.get(k));
      if (!box) continue;
      const data: AreaData = {
        name: a.name, color: a.color ?? '#8b9bff',
        onRename: () => onAskName(tr('Rinomina area', 'Rename area'), a.name, (name) => onDiagramOps([d({ op: 'UpdateArea', name: a.name, area: { ...a, name } })])),
        onColor: (c: string) => onDiagramOps([d({ op: 'UpdateArea', name: a.name, area: { ...a, color: c } })]),
        onDelete: () => onDiagramOps([d({ op: 'RemoveArea', name: a.name })]),
      };
      nodes.unshift({ id: `area:${a.name}`, type: 'area', position: { x: box.x, y: box.y }, width: box.w, height: box.h, measured: { width: box.w, height: box.h }, draggable: false, selectable: false, focusable: false, zIndex: -1, data });
      nodes.push({ id: `area-label:${a.name}`, type: 'areaLabel', position: { x: box.x, y: box.y }, width: 160, height: 28, measured: { width: 160, height: 28 }, draggable: false, selectable: false, data });
    }
    (diagram?.notes ?? []).forEach((n, i) => {
      nodes.push({
        id: `note:${i}`, type: 'note', position: dragging.get(`note:${i}`) ?? { x: n.x, y: n.y }, width: 180, height: 80, measured: { width: 180, height: 80 },
        data: {
          text: n.text, color: n.color ?? undefined,
          onEdit: (text: string) => onDiagramOps([d({ op: 'UpdateNote', index: i, note: { ...n, text } })]),
          onColor: (c: string) => onDiagramOps([d({ op: 'UpdateNote', index: i, note: { ...n, color: c } })]),
          onDelete: () => onDiagramOps([d({ op: 'RemoveNote', index: i })]),
        } satisfies NoteData,
      });
    });
    for (const t of ghosts?.tables ?? []) {
      const k = tkey(t), p = ghosts!.layout.get(k), s = nodeSize(t);
      if (!p) continue;
      nodes.push({
        id: `ghost:${k}`, type: 'table', position: p, draggable: false, selectable: false,
        width: s.w, height: s.h, measured: { width: s.w, height: s.h },
        data: { table: t, cols: t.columns.map((c) => c.name), selected: false, hl: new Set(), bad: false, ghost: ghosts!.conflicts.has(k) ? 'conflict' : 'new' } satisfies TableData,
      });
    }
    return { nodes, edges };
  }, [tables, layout, dragging, bad, review, reading, reviewAt, selected, hoverEdge, ghosts, diagram, entities, show, d, onDiagramOps, onAskName, picked]);

  // Positions as saved, not the ones of a drag in progress: names do not jump around while a table moves.
  const sketchItems = useMemo((): SketchItem[] => [
    ...tables.map((t) => ({ id: tkey(t), t, p: layout.get(tkey(t)), s: nodeSize(t, visibleColumns(t, entities.get(tkey(t)), show)) })),
    ...(ghosts?.tables ?? []).map((t) => ({ id: `ghost:${tkey(t)}`, t, p: ghosts!.layout.get(tkey(t)), s: nodeSize(t) })),
  ].map(({ id, t, p, s }) => ({ id, name: t.name.name, x: p?.x ?? 0, y: p?.y ?? 0, w: s.w, h: s.h })), [tables, layout, entities, show, ghosts]);

  const onNodesChange = (changes: NodeChange[]) => {
    for (const c of changes) {
      if (c.type !== 'position') continue;
      if (c.dragging && c.position) dragRef.current = new Map(dragRef.current).set(c.id, c.position);
      if (c.dragging === false) {
        const id = c.id, last = dragRef.current.get(id);
        const settle = () => {
          const next = new Map(dragRef.current);
          next.delete(id);
          dragRef.current = next;
          setDragging(next);
        };
        const note = id.startsWith('note:') ? diagram?.notes[Number(id.slice(5))] : undefined;
        if (last && note) onDiagramOps([d({ op: 'UpdateNote', index: Number(id.slice(5)), note: { ...note, x: Math.round(last.x), y: Math.round(last.y) } })], `move:${id}`).finally(settle);
        else if (last) onMoved(id, last).finally(settle);
        else settle();
      }
      setDragging(dragRef.current);
    }
  };

  const colors = (pick: (c: string) => void): MenuItem[] => AREA_COLORS.map((c) => ({
    label: <span style={{ display: 'flex', gap: 8, alignItems: 'center' }}><span style={{ width: 10, height: 10, borderRadius: 3, background: c }} />{tr('Colore ', 'Color ')}{c}</span>, onClick: () => pick(c),
  }));
  const newNote = (at: Pos) => onDiagramOps([d({ op: 'AddNote', note: { text: tr('Nota', 'Note'), x: at.x, y: at.y, color: null, attach: null } })]);
  const newArea = () => onAskName(tr('Nuova area', 'New area'), '', (name) => { void onDiagramOps([d({ op: 'AddArea', area: { name, color: null, tables: picked } })]); setPicked([]); });

  /** End of a drag from a column: onto a row (that column) or the header of a table, then pick the Cardinality. */
  const onConnectEnd = (e: MouseEvent | TouchEvent, c: FinalConnectionState) => {
    const p = 'changedTouches' in e ? e.changedTouches[0] : e;
    const col = (h?: string | null) => (h ?? '').replace(/-(ls|rs|l|r)$/, '');
    const under = document.elementFromPoint(p.clientX, p.clientY);
    const node = under?.closest<HTMLElement>('.react-flow__node-table');
    const to = c.isValid && c.toNode ? c.toNode.id : node?.dataset.id;
    if (!c.fromNode || !c.fromHandle || !to || to.startsWith('ghost:')) return;
    const row = under?.closest('.trow')?.querySelector('[data-handleid]')?.getAttribute('data-handleid');
    const toCol = c.isValid && c.toHandle ? col(c.toHandle.id) : row ? col(row) : undefined;
    const from = c.fromNode.id, fromCol = col(c.fromHandle.id);
    if (from === to && toCol === fromCol) return;
    const name = (k: string) => parseKey(k, tables).name;
    const opt = (kind: LinkKind, what: string): MenuItem => ({ label: <><b className="mono">{kind}</b><span className="faint">{what}</span></>, onClick: () => onLink(from, fromCol, to, toCol, kind) });
    setCtx({
      x: p.clientX, y: p.clientY, label: tr('Tipo di relazione', 'Relationship type'), items: [
        opt('N:1', tr('chiave esterna su {0}', 'foreign key on {0}', name(from))),
        opt('1:1', tr('chiave esterna + UNIQUE su {0}', 'foreign key + UNIQUE on {0}', name(from))),
        ...(from === to ? [] : [opt('1:N', tr('chiave esterna su {0}', 'foreign key on {0}', name(to)))]),
      ],
    });
  };

  const onNodeMenu = (e: React.MouseEvent, n: Node) => {
    e.preventDefault();
    const at = { x: e.clientX, y: e.clientY };
    if (n.type === 'table' && !n.id.startsWith('ghost:')) {
      const t = (n.data as TableData).table, k = n.id;
      const entity = entities.get(k);
      const mode = (m: Show): MenuItem => {
        const label = { columns: tr('Tutte le colonne', 'All columns'), keys: tr('Solo chiavi', 'Keys only'), names: tr('Solo nome', 'Name only') }[m];
        const want = visibleColumns(t, undefined, m);
        const now = visibleColumns(t, entity, show);
        return { label, checked: entity?.columns ? now.join() === want.join() : m === show, onClick: () => onDiagramOps([d({ op: 'SetEntityColumns', table: k, columns: m === show ? null : want })]) };
      };
      setCtx({
        ...at, label: tr('Tabella {0}', 'Table {0}', k), items: [
          { label: tr('Apri nell\'Inspector', 'Open in the Inspector'), onClick: () => onSelect(k) },
          ...(onReadData ? [{ label: tr('Leggi dati…', 'Read data…'), onClick: () => onReadData(k) }] : []),
          ...(onAnalyze ? [{ label: <><Sparkles size={13} />{tr('Analizza questa tabella', 'Analyze this table')}</>, onClick: () => onAnalyze(k) }] : []),
          'sep', mode('columns'), mode('keys'), mode('names'), 'sep',
          ...(path === MAIN_DIAGRAM ? [] : [{ label: tr('Togli dal diagramma', 'Remove from the diagram'), onClick: () => void onDiagramOps([d({ op: 'RemoveEntities', tables: [k] })]) }]),
          { label: tr('Elimina tabella…', 'Delete table…'), danger: true, onClick: () => onDeleteTable(k) },
        ],
      });
    } else if (n.type === 'area' || n.type === 'areaLabel') {
      const a = n.data as AreaData;
      setCtx({ ...at, label: `Area ${a.name}`, items: [{ label: tr('Rinomina…', 'Rename…'), onClick: a.onRename }, ...colors(a.onColor), 'sep', { label: tr('Elimina area', 'Delete area'), danger: true, onClick: a.onDelete }] });
    } else if (n.type === 'note') {
      const note = n.data as NoteData;
      setCtx({
        ...at, label: tr('Nota', 'Note'), items: [
          { label: tr('Modifica testo…', 'Edit text…'), onClick: () => onAskName(tr('Modifica nota', 'Edit note'), note.text, note.onEdit) },
          ...colors(note.onColor), 'sep', { label: tr('Elimina nota', 'Delete note'), danger: true, onClick: note.onDelete },
        ],
      });
    }
  };

  const onEdgeMenu = (e: React.MouseEvent, edge: Edge) => {
    e.preventDefault();
    const { fk, from } = edge.data as FkData;
    const t = tables.find((x) => tkey(x) === from)!;
    const card = cardinality(t, fk), lock = cardinalityLock(t, fk);
    setCtx({
      x: e.clientX, y: e.clientY, label: tr('Chiave esterna {0}', 'Foreign key {0}', fk.name), items: [
        { label: tr('1:1 · uno a uno', '1:1 · one to one'), checked: card === '1:1', onClick: () => onCardinality(from, fk.name, '1:1') },
        { label: tr('N:1 · molti a uno', 'N:1 · many to one'), checked: card === 'N:1', disabled: !!lock, title: lock, onClick: () => onCardinality(from, fk.name, 'N:1') },
        'sep', { label: tr('Elimina chiave esterna', 'Delete foreign key'), danger: true, onClick: () => onDropFk(from, fk.name) },
      ],
    });
  };

  const onPaneMenu = (e: React.MouseEvent | MouseEvent) => {
    e.preventDefault();
    const at = flowAt(e.clientX, e.clientY);
    setCtx({
      x: e.clientX, y: e.clientY, label: tr('Diagramma', 'Diagram'), items: [
        { label: tr('Nuova tabella qui', 'New table here'), onClick: () => onAddTable(at) },
        { label: tr('Nuova nota', 'New note'), onClick: () => void newNote(at) },
        { label: picked.length ? tr('Nuova area ({0} tabelle)', 'New area ({0} tables)', picked.length) : tr('Nuova area', 'New area'), disabled: !picked.length, title: picked.length ? undefined : tr('Seleziona prima le tabelle con Maiusc+clic', 'First select the tables with Shift+click'), onClick: newArea },
        'sep',
        { label: tr('Disponi', 'Arrange'), onClick: onAutoLayout },
        { label: tr('Adatta alla vista', 'Fit to view'), onClick: () => void rf.fitView({ padding: 0.08, maxZoom: 1, duration: 200 }) },
        ...(onAnalyze ? ['sep' as const, { label: <><Sparkles size={13} />{path === MAIN_DIAGRAM ? tr('Analizza il Progetto', 'Analyze the Project') : tr('Analizza il diagramma', 'Analyze the diagram')}</>, onClick: () => onAnalyze() }] : []),
      ],
    });
  };

  return (
    <main className="canvas" ref={main} onMouseMove={(e) => { pointer.current = { x: e.clientX, y: e.clientY }; }}
      onDragOver={(e) => { if (onDdl && e.dataTransfer.types.includes('Files')) e.preventDefault(); }} onDrop={onDrop}>
      <CrowMarkers />
      <SketchProvider items={sketchItems} off={exporting}>
      <ReactFlow
        nodes={nodes} edges={edges} nodeTypes={nodeTypes} edgeTypes={edgeTypes}
        onNodesChange={onNodesChange} onNodeClick={(e, n) => {
          if (n.type !== 'table' || n.id.startsWith('ghost:')) return;
          // Shift-click picks several tables (for an area); a plain click selects one.
          if (e.shiftKey) setPicked((p) => (p.includes(n.id) ? p.filter((x) => x !== n.id) : [...p, n.id]));
          else { setPicked([]); onSelect(n.id); }
        }} onPaneClick={() => { setPicked([]); onSelect(undefined); }}
        onEdgeMouseEnter={(_, e) => setHoverEdge(e.id)} onEdgeMouseLeave={() => setHoverEdge(undefined)}
        onNodeContextMenu={onNodeMenu} onEdgeContextMenu={onEdgeMenu} onPaneContextMenu={onPaneMenu}
        nodesConnectable deleteKeyCode={null} onConnectEnd={onConnectEnd} defaultViewport={{ x: 0, y: 0, zoom: 1 }} minZoom={0.1} maxZoom={2}
        onlyRenderVisibleElements={!exporting}
      >
        <Background variant={BackgroundVariant.Dots} gap={20} size={1} color="var(--grid)" />
        <MiniMap pannable zoomable position="bottom-right" nodeBorderRadius={3} nodeColor={miniColor} nodeStrokeColor="transparent" maskColor="var(--mask)" />
      </ReactFlow>
      </SketchProvider>
      <div className="canvas-tools" role="toolbar" aria-label={tr('Strumenti', 'Tools')} aria-orientation="vertical">
        <button className="tool primary" onClick={addAtCentre} aria-label={tr('Tabella', 'Table')} title={tr('Nuova tabella (N)', 'New table (N)')}><Plus size={18} /></button>
        <button className="tool" aria-label={tr('Nota', 'Note')} title={tr('Nuova nota', 'New note')} onClick={() => {
          const r = document.querySelector('.canvas')!.getBoundingClientRect();
          void newNote(flowAt(r.left + r.width / 2, r.top + r.height / 4));
        }}><StickyNote size={17} /></button>
        {picked.length > 0 && <button className="tool" aria-label={tr('Crea area ({0})', 'Create area ({0})', picked.length)} title={tr('Raggruppa le {0} tabelle selezionate in un\'area', 'Group the {0} selected tables in an area', picked.length)} onClick={newArea}><Group size={17} /></button>}
        <span className="tool-sep" />
        <button className="tool" aria-label={tr('Disponi', 'Arrange')} title={tr('Disponi le tabelle automaticamente (si annulla con Ctrl+Z)', 'Arrange the tables automatically (undo with Ctrl+Z)')} onClick={onAutoLayout}><LayoutTemplate size={17} /></button>
        <Menu label={tr('Vista', 'View')} trigger={(open) => <button className="tool" aria-label={tr('Vista', 'View')} title={tr('Cosa mostrare nelle tabelle', 'What to show in the tables')} aria-haspopup="menu" onClick={open}><Eye size={17} /></button>}
          items={[
            { heading: tr('Mostra nelle tabelle', 'Show in the tables') },
            ...([['columns', tr('Colonne', 'Columns')], ['keys', tr('Solo chiavi', 'Keys only')], ['names', tr('Solo nomi', 'Names only')]] as const).map(([v, label]) => ({ label, checked: show === v, onClick: () => onDiagramOps([d({ op: 'SetShow', show: v })]) })),
            'sep', { heading: tr('Legenda', 'Legend') },
            { label: <span className="legend-item"><b>PK</b>{tr(' chiave primaria · ', ' primary key · ')}<b>FK</b>{tr(' chiave esterna · ', ' foreign key · ')}<b>NN</b> not null · <b>UQ</b> unique · <b>DF</b> default</span>, disabled: true, onClick: () => {} },
          ]} />
      </div>
      <ZoomControls />
      {reviewBar}
      {tables.length === 0 && (
        <div className="canvas-hint">
          <div>
            <div style={{ fontSize: 14, fontWeight: 600 }}>{tr('Il Progetto è vuoto', 'The Project is empty')}</div>
            <div className="muted" style={{ margin: '6px 0 14px' }}>{tr('Aggiungi la prima tabella, oppure scrivi file .sql nella cartella schema/.', 'Add the first table, or write .sql files in the schema/ folder.')}</div>
            <button className="btn primary" onClick={addAtCentre}><Plus size={14} />{tr('Nuova tabella', 'New table')}</button>
          </div>
        </div>
      )}
      {ctx && <ContextMenu {...ctx} onClose={closeCtx} />}
    </main>
  );
}
