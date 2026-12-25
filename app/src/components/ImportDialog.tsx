import { useRef, useState } from 'react';
import { FileUp } from 'lucide-react';
import type { NameStyle, SourceDialect } from '../api/bindings';
import { LEVEL_COLOR, lineLevels } from '../lib/importing';
import { ImportReview, type ReviewState } from './ImportReview';
import { Dialog, Sql } from './ui';
import { tr } from '../lib/lang';

/** "Importa": source on the left, Postgres on the right, the chosen statement's detail below. */
export function ImportDialog({ source, state, conflicts, busy, onSource, onChange, onDialect, style, onStyle, onImport, onClose }: {
  source: string; state: ReviewState | null; conflicts: string[]; busy: boolean;
  onSource: (text: string) => void; onChange: (s: ReviewState) => void; onDialect: (d: SourceDialect) => void; style: NameStyle; onStyle: (s: NameStyle) => void; onImport: () => void; onClose: () => void;
}) {
  const [sel, setSel] = useState<number>();
  const file = useRef<HTMLInputElement>(null);
  const levels = state ? lineLevels(state.conversion.statements) : new Map();
  const statements = state?.conversion.statements ?? [];
  const lines = source.split('\n');
  return (
    <Dialog width={1120} title={tr('Importa DDL da un altro database', 'Import DDL from another database')} sub={tr('MySQL, MariaDB, SQL Server o SQLite, convertito in PostgreSQL. Incolla il testo o apri un file .sql.', 'MySQL, MariaDB, SQL Server or SQLite, converted to PostgreSQL. Paste the text or open a .sql file.')}
      onClose={onClose}
      footer={<>
        <input ref={file} type="file" accept=".sql,text/plain" hidden aria-label={tr('File SQL', 'SQL file')} onChange={async (e) => { const f = e.target.files?.[0]; if (f) onSource(await f.text()); }} />
        <button className="btn" onClick={() => file.current?.click()}><FileUp size={14} />{tr('Apri file .sql', 'Open .sql file')}</button>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className="btn primary" disabled={!state || busy || state.conversion.tables.length + statements.filter((s) => s.postgres).length === 0} onClick={onImport}>{tr('Importa', 'Import')}</button>
      </>}>
      <div style={{ display: 'grid', gridTemplateColumns: '1fr 1fr', minHeight: 0, borderTop: '1px solid var(--border)' }}>
        <div style={{ display: 'grid', gridTemplateColumns: '6px 1fr', borderRight: '1px solid var(--border)' }}>
          <div aria-hidden style={{ paddingTop: 12 }}>
            {lines.map((_, i) => <div key={i} style={{ height: 19, background: levels.has(i + 1) ? LEVEL_COLOR[levels.get(i + 1) as keyof typeof LEVEL_COLOR] : 'transparent' }} />)}
          </div>
          <textarea aria-label={tr('Sorgente', 'Source')} className="code" spellCheck={false} value={source} onChange={(e) => onSource(e.target.value)}
            placeholder="CREATE TABLE `customer` (...);"
            style={{ resize: 'none', height: '46vh', border: 0, padding: '12px 14px', lineHeight: '19px', background: 'transparent', color: 'var(--text)', outline: 'none' }} />
        </div>
        <ol aria-label={tr('Risultato PostgreSQL', 'PostgreSQL result')} className="code" style={{ listStyle: 'none', margin: 0, padding: 0, height: '46vh', overflow: 'auto' }}>
          {statements.map((s, i) => (
            <li key={i}>
              <button onClick={() => setSel(i)} aria-pressed={sel === i}
                style={{ all: 'unset', display: 'block', width: '100%', boxSizing: 'border-box', cursor: 'pointer', padding: '8px 14px', borderLeft: `3px solid ${LEVEL_COLOR[s.level]}`, background: sel === i ? 'var(--accent-soft)' : undefined }}>
                <div className="faint" style={{ fontFamily: 'var(--sans)', fontSize: 11 }}>{tr('righe ', 'lines ')}{s.line}–{s.end_line}</div>
                {s.postgres ? s.postgres.split('\n').map((l, j) => <div key={j} style={{ whiteSpace: 'pre' }}><Sql text={l} /></div>) : <div className="muted" style={{ fontFamily: 'var(--sans)' }}>{tr('— nessun risultato —', '— no result —')}</div>}
              </button>
            </li>
          ))}
        </ol>
      </div>
      {state && (
        <div style={{ padding: '14px 20px', maxHeight: '24vh', overflow: 'auto', borderTop: '1px solid var(--border)' }}>
          <ImportReview state={state} conflicts={conflicts} onChange={onChange} onDialect={onDialect} style={style} onStyle={onStyle} only={sel} />
        </div>
      )}
    </Dialog>
  );
}
