import { useEffect, useRef, useState } from 'react';
import type { Diagram, ExportDoc, ProjectView, Usage } from '../api/bindings';
import { DocsView, TableDoc } from '../components/Docs';
import { autoLayout, MAIN_DIAGRAM, tkey } from '../lib/model';
import { ExportDiagram } from './ExportDiagram';
import { tr } from '../lib/lang';
import { shown } from '../lib/names';

/** "Tutte le tabelle" when the Project has no main diagram file: every table, laid out like the app does. */
const allTables = (doc: ExportDoc): Diagram => ({
  diagram: tr('Tutte le tabelle', 'All tables'), show: 'columns', areas: [], notes: [],
  entities: [...autoLayout(doc.tables)].map(([ref, p]) => ({ ref, x: p.x, y: p.y, color: null, columns: null, ai: null })),
});

const safeDecode = (s: string) => { try { return decodeURIComponent(s); } catch { return s; } };

/** Hash routes: `#/doc/<schema.table>`, `#/diagram` (list) and `#/diagram/<encoded path>`; default `#/doc`. */
function useRoute() {
  const [hash, setHash] = useState(location.hash);
  useEffect(() => {
    const on = () => setHash(location.hash);
    window.addEventListener('hashchange', on);
    return () => window.removeEventListener('hashchange', on);
  }, []);
  const [, page = 'doc', rest = ''] = hash.match(/^#\/(\w+)\/?(.*)$/) ?? [];
  return { page, rest: safeDecode(rest) };
}

/** One diagram, explorable like the app (zoom, pan), and under it the documentation of its tables; a click on a table goes to its page. */
function SingleDiagram({ doc }: { doc: ExportDoc }) {
  const path = doc.single!;
  const diagram = doc.diagrams[path] ?? allTables(doc);
  const tables = [...doc.tables].sort((a, b) => tkey(a).localeCompare(tkey(b)));
  const scroller = useRef<HTMLDivElement>(null);
  const [lit, setLit] = useState<string>();
  const heightPx = Math.round(window.innerHeight * 0.72);
  const goDoc = (k: string) => {
    const el = document.getElementById(`doc:${k}`);
    if (!el) return;
    // A scroll still under way would swallow the new one: it stops where it is, and the new one starts after that.
    scroller.current?.scrollTo({ top: scroller.current.scrollTop, behavior: 'instant' });
    requestAnimationFrame(() => requestAnimationFrame(() => el.scrollIntoView({ behavior: 'smooth', block: 'start' })));
    setLit(k);
  };
  const usagesOf = (key: string): Usage[] => (doc.views[key] ?? []).map((object) => ({ kind: 'view', object, detail: '', exact: true }));
  return (
    <div ref={scroller} style={{ height: '100%', overflow: 'auto' }}>
      <header className="topbar"><b className="grow">{doc.name}</b><span className="muted">{diagram.diagram}</span></header>
      <div id="diagram"><ExportDiagram diagram={diagram} tables={doc.tables} onOpen={goDoc} heightPx={heightPx} /></div>
      <main className="docs-page" style={{ maxWidth: 900, margin: '0 auto' }}>
        <h1 style={{ fontSize: 18 }}>{tr('Tabelle del diagramma (', 'Tables in the diagram (')}{tables.length})</h1>
        {tables.map((t) => {
          const k = tkey(t);
          return (
            <section key={k} id={`doc:${k}`} aria-label={tr('Tabella {0}', 'Table {0}', shown(k))} className={lit === k ? 'doc-lit' : undefined} style={{ scrollMarginTop: 12, marginBottom: 40 }}>
              <TableDoc table={t} tables={doc.tables} usages={usagesOf(k)} onGo={goDoc} />
              <a className="btn" href="#diagram" onClick={(e) => { e.preventDefault(); scroller.current?.scrollTo({ top: 0, behavior: 'smooth' }); }}>{tr('↑ Torna al diagramma', '↑ Back to the diagram')}</a>
            </section>
          );
        })}
        {!tables.length && <p className="faint">{tr('Il diagramma non ha tabelle.', 'The diagram has no tables.')}</p>}
      </main>
    </div>
  );
}

export function ExportPage({ doc }: { doc: ExportDoc }) {
  const { page, rest } = useRoute();
  if (doc.single) return <SingleDiagram doc={doc} />;
  const top = (
    <header className="topbar">
      <b className="grow">{doc.name}</b>
      <a className="btn" href="#/doc">{tr('Documentazione', 'Documentation')}</a>
      <a className="btn" href="#/diagram">{tr('Diagrammi', 'Diagrams')}</a>
    </header>
  );
  const view: Omit<ProjectView, 'dialect'> = { root: '', name: doc.name, tables: doc.tables, objects: [], diagrams: doc.diagrams, issues: [], review: [], can_undo: false, can_redo: false };

  if (page === 'diagram') {
    const synthetic = !doc.diagrams[MAIN_DIAGRAM] && doc.tables.length > 0;
    const diagram = rest ? doc.diagrams[rest] ?? (synthetic && rest === MAIN_DIAGRAM ? allTables(doc) : undefined) : undefined;
    if (!rest) {
      const list: [string, { diagram: string }][] = [...(synthetic ? [[MAIN_DIAGRAM, { diagram: tr('Tutte le tabelle', 'All tables') }] as [string, { diagram: string }]] : []), ...Object.entries(doc.diagrams)];
      return (
        <>
          {top}
          <main className="docs-page">
            {list.length ? <ul>{list.map(([path, d]) => <li key={path}><a href={`#/diagram/${encodeURIComponent(path)}`}>{d.diagram}</a></li>)}</ul>
              : <p className="faint">{tr('Nessun diagramma.', 'No diagrams.')}</p>}
          </main>
        </>
      );
    }
    return (
      <>
        {top}
        {diagram ? <ExportDiagram diagram={diagram} tables={doc.tables} onOpen={(k) => { location.hash = `#/doc/${encodeURIComponent(k)}`; }} />
          : <p className="faint" style={{ padding: 16 }}>{tr('Diagramma non trovato.', 'Diagram not found.')}</p>}
      </>
    );
  }

  const current = doc.tables.find((t) => tkey(t) === rest) ?? doc.tables[0];
  const key = current ? tkey(current) : '';
  const usages: Usage[] = (doc.views[key] ?? []).map((object) => ({ kind: 'view', object, detail: '', exact: true }));
  return (
    <>
      {top}
      <DocsView view={view} selected={current ? key : undefined} usages={usages} onSelect={(k) => { location.hash = `#/doc/${encodeURIComponent(k)}`; }} />
    </>
  );
}
