import { useState } from 'react';
import { ArrowLeft, ArrowRight, Eye, KeyRound, Link2, Network } from 'lucide-react';
import type { Table, Usage } from '../api/bindings';
import { coverage, docIndex, linked, percent, relations, undocumented } from '../lib/docs';
import { acceptsNull, fkColumns, pkColumns, schemaColor, schemasOf, tkey } from '../lib/model';
import type { ProjectView } from '../api/bindings';
import { Field } from './ui';
import { tr } from '../lib/lang';
import { hasSchemas, shown } from '../lib/names';

const ACTION: Record<string, string> = { NoAction: 'NO ACTION', Restrict: 'RESTRICT', Cascade: 'CASCADE', SetNull: 'SET NULL', SetDefault: 'SET DEFAULT' };

export type CommentFn = (table: Table, column: string | null, comment: string) => Promise<string | undefined>;

const Go = ({ k, onGo }: { k: string; onGo: (k: string) => void }) => <button className="doc-link mono" onClick={() => onGo(k)}>{shown(k)}</button>;

/** A table's documentation: comment, columns, relations and views; comments are edited in place. */
export function TableDoc({ table: t, tables, usages, onGo, onComment, compact }: {
  table: Table; tables: Table[]; usages?: Usage[]; onGo: (k: string) => void; onComment?: CommentFn; compact?: boolean;
}) {
  const key = tkey(t);
  const rel = relations(tables, key);
  const pk = pkColumns(t), fk = fkColumns(t);
  const views = (usages ?? []).filter((u) => u.kind === 'view').map((u) => u.object);
  // Without onComment the page is read-only: the comment is plain text.
  const comment = (column: string | null, value: string, label: string) => !onComment ? (
    value ? <span style={{ whiteSpace: 'pre-wrap' }}>{value}</span> : <span className="faint">{tr('nessun commento', 'no comment')}</span>
  ) : (
    <Field key={`${key}.${column}.${value}`} className="doc-edit" label={label} value={value} placeholder={tr('nessun commento', 'no comment')}
      onCommit={(v) => onComment(t, column, v.trim())} />
  );
  return (
    <article aria-label={tr('Documentazione {0}', 'Documentation {0}', shown(key))} className={compact ? 'doc compact' : 'doc'}>
      {!compact && hasSchemas() && <div className="doc-schema"><span className="dot" style={{ background: schemaColor(t.name.schema) }} aria-hidden />{t.name.schema}</div>}
      {!compact && <h1 className="mono">{t.name.name}</h1>}
      <div className="doc-comment">{comment(null, t.comment ?? '', tr('Commento {0}', 'Comment {0}', shown(key)))}</div>
      {compact && linked(tables, key).length > 0 && (
        <div className="chips" aria-label={tr('Collegata a', 'Linked to')}><span className="faint">{tr('Collegata a', 'Linked to')}</span>{linked(tables, key).map((k) => <button key={k} className="chip-link mono" onClick={() => onGo(k)}>{shown(k)}</button>)}</div>
      )}
      <h2>{tr('Colonne', 'Columns')}{!compact && <span className="doc-sum mono">{t.columns.length}</span>}</h2>
      <table className="doc-cols">
        <thead><tr><th>{tr('Nome', 'Name')}</th><th>{tr('Tipo', 'Type')}</th>{!compact && <th>Null</th>}{!compact && <th>Default</th>}<th>{tr('Descrizione', 'Description')}</th></tr></thead>
        <tbody>
          {t.columns.map((c) => {
            const out = rel.filter((r) => r.dir === 'out' && r.columns.includes(c.name));
            return (
              <tr key={c.name}>
                <td className="mono doc-name">{c.name}{pk.includes(c.name) && <KeyRound size={12} color="var(--accent)" role="img" aria-label={tr('chiave primaria', 'primary key')} />}{fk.includes(c.name) && <Link2 size={12} className="muted" role="img" aria-label={tr('chiave esterna', 'foreign key')} />}</td>
                <td className="mono">{c.data_type}</td>
                {!compact && <td>{acceptsNull(t, c.name) ? tr('sì', 'yes') : 'no'}</td>}
                {!compact && <td className="mono faint doc-def">{c.default ?? ''}</td>}
                <td className={compact ? undefined : 'doc-desc'}>
                  {comment(c.name, c.comment ?? '', tr('Descrizione {0}', 'Description {0}', c.name))}
                  {out.map((r) => <div key={r.name} className="faint" style={{ fontSize: 11.5 }}>→ <Go k={r.table} onGo={onGo} /></div>)}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      {!compact && (
        <>
          <h2>{tr('Relazioni', 'Relationships')}</h2>
          {rel.length === 0 && views.length === 0 && <p className="faint">{tr('Nessuna relazione.', 'No relationships.')}</p>}
          <ul className="doc-rel">
            {rel.map((r) => (
              <li key={`${r.dir}:${r.table}:${r.name}`}>
                {r.dir === 'out' ? <><ArrowRight size={12} />{r.columns.join(', ')} → <Go k={r.table} onGo={onGo} /> <span className="faint">(ON DELETE {ACTION[r.onDelete]})</span></>
                  : <><ArrowLeft size={12} /><Go k={r.table} onGo={onGo} /> → {r.refColumns.join(', ') || tr('chiave primaria', 'primary key')}</>}
              </li>
            ))}
            {views.map((v) => <li key={v}><Eye size={12} />{tr('usata dalla vista ', 'used by the view ')}<span className="mono">{shown(v)}</span></li>)}
          </ul>
        </>
      )}
    </article>
  );
}

/** The Documentazione view: index with search, filters and coverage on the left, the page on the right. */
export function DocsView({ view, selected, usages, onSelect, onComment, onShowInDiagram }: {
  view: Omit<ProjectView, 'dialect'>; selected?: string; usages?: Usage[]; onSelect: (k: string) => void; onComment?: CommentFn; onShowInDiagram?: (k: string) => void;
}) {
  const [q, setQ] = useState('');
  const [only, setOnly] = useState(false);
  const cov = coverage(view.tables);
  const list = docIndex(view.tables, q, only);
  const t = view.tables.find((x) => tkey(x) === selected) ?? list[0] ?? view.tables[0];
  return (
    <div className="docs">
      <aside className="sidebar docs-index" aria-label={tr('Indice documentazione', 'Documentation index')}>
        <input className="input" placeholder={tr('Cerca tabelle e colonne', 'Search tables and columns')} aria-label={tr('Cerca nella documentazione', 'Search the documentation')} value={q} onChange={(e) => setQ(e.target.value)} />
        <label className="muted" style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}>
          <input type="checkbox" className="check" checked={only} onChange={(e) => setOnly(e.target.checked)} />{tr('Solo senza commento', 'Only without a comment')}
        </label>
        <div className="cov" aria-label={tr('Copertura', 'Coverage')}>
          {([[tr('Tabelle', 'Tables'), cov.tables], [tr('Colonne', 'Columns'), cov.columns]] as const).map(([label, v]) => (
            <div key={label}>
              <div style={{ display: 'flex', fontSize: 11.5 }}><span className="muted">{label}{tr(' documentate', ' documented')}</span><span className="mono" style={{ marginLeft: 'auto' }}>{percent(v)}%</span></div>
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
                {hasSchemas() && <div className="section-h" style={{ padding: '8px 4px 4px' }}><span className="dot" style={{ background: schemaColor(s) }} aria-hidden />{s}</div>}
                {tables.map((x) => (
                  <button key={tkey(x)} className={`tree-row${t && tkey(x) === tkey(t) ? ' on' : ''}`} onClick={() => onSelect(tkey(x))}>
                    <span className="grow mono">{x.name.name}</span>{undocumented(x) && <span title={tr('Senza commento', 'Without a comment')} aria-label={tr('senza commento', 'without a comment')} role="img" className="doc-todo" />}
                  </button>
                ))}
              </div>
            );
          })}
          {!list.length && <div className="faint" style={{ padding: 8 }}>{tr('Nessuna tabella', 'No tables')}</div>}
        </div>
      </aside>
      <main className="docs-page">
        {t ? (
          <>
            {onShowInDiagram && <button className="btn" style={{ float: 'right' }} onClick={() => onShowInDiagram(tkey(t))}><Network size={14} />{tr('Mostra nel diagramma', 'Show in the diagram')}</button>}
            <TableDoc table={t} tables={view.tables} usages={usages} onGo={onSelect} onComment={onComment} />
          </>
        ) : <p className="faint">{tr('Il Progetto non ha ancora tabelle.', 'The Project has no tables yet.')}</p>}
      </main>
    </div>
  );
}
