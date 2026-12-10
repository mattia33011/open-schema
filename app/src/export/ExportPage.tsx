import { useEffect, useState } from 'react';
import type { Diagram, ExportDoc, ProjectView, Usage } from '../api/bindings';
import { DocsView } from '../components/Docs';
import { autoLayout, MAIN_DIAGRAM, tkey } from '../lib/model';
import { ExportDiagram } from './ExportDiagram';

/** "Tutte le tabelle" when the Project has no main diagram file: every table, laid out like the app does. */
const allTables = (doc: ExportDoc): Diagram => ({
  diagram: 'Tutte le tabelle', show: 'columns', areas: [], notes: [],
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

export function ExportPage({ doc }: { doc: ExportDoc }) {
  const { page, rest } = useRoute();
  const top = (
    <header className="topbar">
      <b className="grow">{doc.name}</b>
      <a className="btn" href="#/doc">Documentazione</a>
      <a className="btn" href="#/diagram">Diagrammi</a>
    </header>
  );
  const view: ProjectView = { root: '', name: doc.name, tables: doc.tables, objects: [], diagrams: doc.diagrams, issues: [], review: [], can_undo: false, can_redo: false };

  if (page === 'diagram') {
    const synthetic = !doc.diagrams[MAIN_DIAGRAM] && doc.tables.length > 0;
    const diagram = rest ? doc.diagrams[rest] ?? (synthetic && rest === MAIN_DIAGRAM ? allTables(doc) : undefined) : undefined;
    if (!rest) {
      const list: [string, { diagram: string }][] = [...(synthetic ? [[MAIN_DIAGRAM, { diagram: 'Tutte le tabelle' }] as [string, { diagram: string }]] : []), ...Object.entries(doc.diagrams)];
      return (
        <>
          {top}
          <main className="docs-page">
            {list.length ? <ul>{list.map(([path, d]) => <li key={path}><a href={`#/diagram/${encodeURIComponent(path)}`}>{d.diagram}</a></li>)}</ul>
              : <p className="faint">Nessun diagramma.</p>}
          </main>
        </>
      );
    }
    return (
      <>
        {top}
        {diagram ? <ExportDiagram diagram={diagram} tables={doc.tables} onOpen={(k) => { location.hash = `#/doc/${encodeURIComponent(k)}`; }} />
          : <p className="faint" style={{ padding: 16 }}>Diagramma non trovato.</p>}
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
