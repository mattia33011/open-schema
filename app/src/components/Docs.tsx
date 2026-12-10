import { useState } from 'react';
import { ArrowLeft, ArrowRight, Eye, Network } from 'lucide-react';
import type { Table, Usage } from '../api/bindings';
import { coverage, docIndex, linked, percent, relations, undocumented } from '../lib/docs';
import { schemasOf, tkey } from '../lib/model';
import type { ProjectView } from '../api/bindings';
import { Field } from './ui';

const ACTION: Record<string, string> = { NoAction: 'NO ACTION', Restrict: 'RESTRICT', Cascade: 'CASCADE', SetNull: 'SET NULL', SetDefault: 'SET DEFAULT' };

export type CommentFn = (table: Table, column: string | null, comment: string) => Promise<string | undefined>;

const Go = ({ k, onGo }: { k: string; onGo: (k: string) => void }) => <button className="doc-link mono" onClick={() => onGo(k)}>{k}</button>;

/** A table's documentation: comment, columns, relations and views; comments are edited in place. */
export function TableDoc({ table: t, tables, usages, onGo, onComment, compact }: {
  table: Table; tables: Table[]; usages?: Usage[]; onGo: (k: string) => void; onComment?: CommentFn; compact?: boolean;
}) {
  const key = tkey(t);
  const rel = relations(tables, key);
  const views = (usages ?? []).filter((u) => u.kind === 'view').map((u) => u.object);
  // Without onComment the page is read-only: the comment is plain text.
  const comment = (column: string | null, value: string, label: string) => !onComment ? (
    value ? <span style={{ whiteSpace: 'pre-wrap' }}>{value}</span> : <span className="faint">nessun commento</span>
  ) : (
    <Field key={`${key}.${column}.${value}`} className="doc-edit" label={label} value={value} placeholder="nessun commento"
      onCommit={(v) => onComment(t, column, v.trim())} />
  );
  return (
    <article aria-label={`Documentazione ${key}`} className={compact ? 'doc compact' : 'doc'}>
      {!compact && <div className="faint mono">{t.name.schema}</div>}
      {!compact && <h1 className="mono">{t.name.name}</h1>}
      <div className="doc-comment">{comment(null, t.comment ?? '', `Commento ${key}`)}</div>
      {compact && linked(tables, key).length > 0 && (
        <div className="chips" aria-label="Collegata a"><span className="faint">Collegata a</span>{linked(tables, key).map((k) => <button key={k} className="chip-link mono" onClick={() => onGo(k)}>{k}</button>)}</div>
      )}
      <h2>Colonne</h2>
      <table className="doc-cols">
        <thead><tr><th>Nome</th><th>Tipo</th>{!compact && <th>Null</th>}{!compact && <th>Default</th>}<th>Descrizione</th></tr></thead>
        <tbody>
          {t.columns.map((c) => {
            const out = rel.filter((r) => r.dir === 'out' && r.columns.includes(c.name));
            return (
              <tr key={c.name}>
                <td className="mono" style={{ fontWeight: 600 }}>{c.name}</td>
                <td className="mono">{c.data_type}</td>
                {!compact && <td>{c.not_null ? 'no' : 'sì'}</td>}
                {!compact && <td className="mono faint">{c.default ?? ''}</td>}
                <td>
                  {comment(c.name, c.comment ?? '', `Descrizione ${c.name}`)}
                  {out.map((r) => <div key={r.name} className="faint" style={{ fontSize: 11.5 }}>→ <Go k={r.table} onGo={onGo} /></div>)}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {!compact && (
        <>
          <h2>Relazioni</h2>
          {rel.length === 0 && views.length === 0 && <p className="faint">Nessuna relazione.</p>}
          <ul className="doc-rel">
            {rel.map((r) => (
              <li key={`${r.dir}:${r.table}:${r.name}`}>
                {r.dir === 'out' ? <><ArrowRight size={12} />{r.columns.join(', ')} → <Go k={r.table} onGo={onGo} /> <span className="faint">(ON DELETE {ACTION[r.onDelete]})</span></>
                  : <><ArrowLeft size={12} /><Go k={r.table} onGo={onGo} /> → {r.refColumns.join(', ') || 'chiave primaria'}</>}
              </li>
            ))}
            {views.map((v) => <li key={v}><Eye size={12} />usata dalla vista <span className="mono">{v}</span></li>)}
          </ul>
        </>
      )}
    </article>
  );
}

/** The Documentazione view: index with search, filters and coverage on the left, the page on the right. */
export function DocsView({ view, selected, usages, onSelect, onComment, onShowInDiagram }: {
  view: ProjectView; selected?: string; usages?: Usage[]; onSelect: (k: string) => void; onComment?: CommentFn; onShowInDiagram?: (k: string) => void;
}) {
  const [q, setQ] = useState('');
  const [only, setOnly] = useState(false);
  const cov = coverage(view.tables);
  const list = docIndex(view.tables, q, only);
  const t = view.tables.find((x) => tkey(x) === selected) ?? list[0] ?? view.tables[0];
  return (
    <div className="docs">
      <aside className="sidebar docs-index" aria-label="Indice documentazione">
        <input className="input" placeholder="Cerca tabelle e colonne" aria-label="Cerca nella documentazione" value={q} onChange={(e) => setQ(e.target.value)} />
        <label className="muted" style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}>
          <input type="checkbox" className="check" checked={only} onChange={(e) => setOnly(e.target.checked)} />Solo senza commento
        </label>
        <div className="cov" aria-label="Copertura">
          {([['Tabelle', cov.tables], ['Colonne', cov.columns]] as const).map(([label, v]) => (
            <div key={label}>
              <div style={{ display: 'flex', fontSize: 11.5 }}><span className="muted">{label} documentate</span><span className="mono" style={{ marginLeft: 'auto' }}>{percent(v)}%</span></div>
              <div className="bar"><span style={{ width: `${percent(v)}%` }} /></div>
            </div>
          ))}
        </div>
        <div className="tree" style={{ padding: 0 }}>
          {schemasOf(view).map((s) => {
            const tables = list.filter((x) => x.name.schema === s);
            if (!tables.length) return null;
            return (
              <div key={s}>
                <div className="section-h" style={{ padding: '8px 4px 4px' }}>{s}</div>
                {tables.map((x) => (
                  <button key={tkey(x)} className={`tree-row${t && tkey(x) === tkey(t) ? ' on' : ''}`} onClick={() => onSelect(tkey(x))}>
                    <span className="grow mono">{x.name.name}</span>{undocumented(x) && <span title="Senza commento" aria-label="senza commento" style={{ color: 'var(--yellow)' }}>●</span>}
                  </button>
                ))}
              </div>
            );
          })}
          {!list.length && <div className="faint" style={{ padding: 8 }}>Nessuna tabella</div>}
        </div>
      </aside>
      <main className="docs-page">
        {t ? (
          <>
            {onShowInDiagram && <button className="btn" style={{ float: 'right' }} onClick={() => onShowInDiagram(tkey(t))}><Network size={14} />Mostra nel diagramma</button>}
            <TableDoc table={t} tables={view.tables} usages={usages} onGo={onSelect} onComment={onComment} />
          </>
        ) : <p className="faint">Il Progetto non ha ancora tabelle.</p>}
      </main>
    </div>
  );
}
