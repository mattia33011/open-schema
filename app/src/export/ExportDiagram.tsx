import { Background, BackgroundVariant, Controls, Handle, MiniMap, Position, ReactFlow, getNodesBounds, getViewportForBounds, useStore, type Edge, type Node, type NodeProps } from '@xyflow/react';
import { KeyRound, Link2, Table2 } from 'lucide-react';
import '@xyflow/react/dist/style.css';
import type { Diagram, Table } from '../api/bindings';
import { CrowMarkers, FkEdge, type FkData, type TableData } from '../components/Canvas';
import { cardinality, optional } from '../lib/links';
import { areaBox, fkColumns, flagsOf, nodeSize, pkColumns, qkey, refColumns, tkey, visibleColumns } from '../lib/model';

const AreaNode = ({ data, width, height }: NodeProps<Node<{ name: string; color: string }>>) => (
  <div className="area" style={{ width, height, borderColor: data.color, background: `color-mix(in srgb, ${data.color} 7%, transparent)` }}>
    <span className="mono" style={{ color: data.color, margin: '6px 10px', display: 'inline-block', fontSize: 12, fontWeight: 600 }}>{data.name}</span>
  </div>
);

const NoteNode = ({ data }: NodeProps<Node<{ text: string; color?: string }>>) => (
  <div className="note" style={data.color ? { borderColor: data.color } : undefined}><div className="note-text">{data.text}</div></div>
);

/** Same look as the canvas' table, but only the columns an arc touches get handles: 500 tables would otherwise carry tens of thousands of them. */
const TableNode = ({ data }: NodeProps<Node<TableData & { handles: Set<string> }>>) => {
  const { table: t } = data;
  const lite = useStore((s) => s.transform[2] < 0.45);
  const fk = new Set(fkColumns(t)), pk = new Set(pkColumns(t));
  return (
    <div className="tnode">
      <div className="tnode-h"><Table2 size={13} className="muted" />{t.name.name}</div>
      {t.columns.filter((c) => data.cols.includes(c.name)).map((c) => (
        <div key={c.name} className="trow">
          {data.handles.has(c.name) && ['l', 'r'].flatMap((side) => [
            <Handle key={`${side}t`} type="target" position={side === 'l' ? Position.Left : Position.Right} id={`${c.name}-${side}`} />,
            <Handle key={`${side}s`} type="source" position={side === 'l' ? Position.Left : Position.Right} id={`${c.name}-${side}s`} />,
          ])}
          {!lite && <>
            {pk.has(c.name) ? <KeyRound size={11} className="muted" /> : fk.has(c.name) ? <Link2 size={11} className="muted" /> : <span />}
            <span>{c.name}</span>
            <span style={{ display: 'flex', gap: 2 }}>{flagsOf(t, c.name).map((f) => <span key={f} className="flag">{f}</span>)}</span>
            <span className="t">{c.data_type}</span>
          </>}
        </div>
      ))}
    </div>
  );
};

const nodeTypes = { table: TableNode, area: AreaNode, note: NoteNode };
const edgeTypes = { fk: FkEdge };

/** One diagram of the documentation, read-only: a click on a table opens its page. */
export function ExportDiagram({ diagram, tables, onOpen, heightPx }: { diagram: Diagram; tables: Table[]; onOpen: (key: string) => void; /** Height of the block when the diagram is not the whole page. */ heightPx?: number }) {
  const byKey = new Map(tables.map((t) => [tkey(t), t]));
  const entities = new Map(diagram.entities.map((e) => [e.ref, e]));
  const shown = tables.filter((t) => entities.has(tkey(t)));
  const layout = new Map(diagram.entities.map((e) => [e.ref, { x: e.x, y: e.y }]));
  const cols = new Map(shown.map((t) => [tkey(t), visibleColumns(t, entities.get(tkey(t)), diagram.show)]));
  const sizes = new Map(shown.map((t) => [tkey(t), nodeSize(t, cols.get(tkey(t)))]));

  // Columns that an arc starts or ends on.
  const hot = new Map<string, Set<string>>();
  const mark = (k: string, c: string) => hot.set(k, (hot.get(k) ?? new Set()).add(c));
  for (const t of shown) for (const fk of t.foreign_keys) {
    const to = qkey(fk.ref_table);
    if (!sizes.has(to)) continue;
    mark(tkey(t), fk.columns[0]);
    mark(to, refColumns(fk.ref_columns, byKey.get(to))[0] ?? '');
  }

  const nodes: Node[] = [
    ...diagram.areas.flatMap((a): Node[] => {
      const box = areaBox(a, layout, (k) => sizes.get(k));
      return box ? [{ id: `area:${a.name}`, type: 'area', position: { x: box.x, y: box.y }, width: box.w, height: box.h, measured: { width: box.w, height: box.h },
        selectable: false, focusable: false, zIndex: -1, data: { name: a.name, color: a.color ?? '#8b9bff' } }] : [];
    }),
    ...shown.map((t): Node => {
      const k = tkey(t), s = sizes.get(k)!;
      return { id: k, type: 'table', position: layout.get(k)!, width: s.w, height: s.h, measured: { width: s.w, height: s.h },
        data: { table: t, cols: cols.get(k)!, selected: false, hl: new Set(), bad: false, handles: hot.get(k) ?? new Set<string>() } satisfies TableData & { handles: Set<string> } };
    }),
    ...diagram.notes.map((n, i): Node => ({ id: `note:${i}`, type: 'note', position: { x: n.x, y: n.y }, width: 180, height: 80, measured: { width: 180, height: 80 },
      selectable: false, data: { text: n.text, color: n.color ?? undefined } })),
  ];

  // Same routing as the editable canvas: from the referenced table to the child table.
  const edges: Edge<FkData>[] = [];
  for (const t of shown) {
    const from = tkey(t);
    for (const fk of t.foreign_keys) {
      const to = qkey(fk.ref_table);
      if (!sizes.has(to)) continue;
      const toCols = refColumns(fk.ref_columns, byKey.get(to));
      const a = layout.get(to)!, b = layout.get(from)!;
      const self = to === from;
      const leftToRight = self || a.x + sizes.get(to)!.w / 2 < b.x + sizes.get(from)!.w / 2;
      edges.push({
        id: `${from}:${fk.name}`, type: 'fk', source: to, target: from,
        sourceHandle: `${toCols[0] ?? ''}-${leftToRight ? 'rs' : 'ls'}`, targetHandle: `${fk.columns[0]}-${self ? 'r' : leftToRight ? 'l' : 'r'}`,
        data: { fk, from, to, toCols, hovered: false, active: false, card: cardinality(t, fk), opt: optional(t, fk) },
      });
    }
  }

  // The first render already has the fitted zoom: at a low zoom the rows are skipped (see TableNode),
  // while fitting after a render at 100% would first draw every row of every table.
  const viewport = nodes.length ? getViewportForBounds(getNodesBounds(nodes), window.innerWidth, heightPx ?? window.innerHeight - 44, 0.1, 2, 0.1) : undefined;
  return (
    <div className="canvas" style={heightPx ? { flex: 'none', height: heightPx } : undefined}>
      <CrowMarkers />
      <ReactFlow
        nodes={nodes} edges={edges} nodeTypes={nodeTypes} edgeTypes={edgeTypes}
        nodesDraggable={false} nodesConnectable={false} elementsSelectable onlyRenderVisibleElements defaultViewport={viewport}
        onNodeClick={(_, n) => { if (n.type === 'table') onOpen(n.id); }}
        minZoom={0.1} maxZoom={2}
      >
        <Background variant={BackgroundVariant.Dots} gap={20} size={1} color="var(--grid)" />
        <Controls showInteractive={false} />
        {nodes.length <= 150 && <MiniMap pannable zoomable position="bottom-right" nodeBorderRadius={3} nodeColor="var(--raised)" nodeStrokeColor="var(--border-strong)" maskColor="var(--mask)" />}
      </ReactFlow>
    </div>
  );
}
