import { FileDown, X } from 'lucide-react';
import type { NameStyle, SourceDialect } from '../api/bindings';
import { ImportReview, type ReviewState } from './ImportReview';

/** Right-hand column while pasted or dropped DDL waits on the canvas as ghost tables. */
export function ImportPanel({ state, conflicts, busy, onChange, onDialect, style, onStyle, onImport, onCancel }: {
  state: ReviewState; conflicts: string[]; busy: boolean;
  onChange: (s: ReviewState) => void; onDialect: (d: SourceDialect) => void; style: NameStyle; onStyle: (s: NameStyle) => void; onImport: () => void; onCancel: () => void;
}) {
  const tables = state.conversion.tables.length;
  return (
    <aside className="inspector" aria-label="Import DDL">
      <div className="dialog-h" style={{ borderBottom: '1px solid var(--border)' }}>
        <div style={{ flex: 1 }}>
          <h2 style={{ margin: 0, fontSize: 14 }}>Importa DDL</h2>
          <div className="muted" style={{ marginTop: 4, fontSize: 12 }}>{tables} tabell{tables === 1 ? 'a' : 'e'} pronte nel punto d'incollo</div>
        </div>
        <button className="icon-btn" aria-label="Annulla import" onClick={onCancel}><X size={16} /></button>
      </div>
      <div style={{ padding: 16, overflow: 'auto', flex: 1 }}>
        <ImportReview state={state} conflicts={conflicts} onChange={onChange} onDialect={onDialect} style={style} onStyle={onStyle} />
      </div>
      <div className="dialog-f">
        <span className="spacer" />
        <button className="btn" onClick={onCancel}>Annulla</button>
        <button className="btn primary" disabled={busy} onClick={onImport}><FileDown size={14} />Importa qui</button>
      </div>
    </aside>
  );
}
