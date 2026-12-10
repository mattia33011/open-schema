import { useEffect, useState } from 'react';
import { core, errorText, type SchemaView } from '../api/core';
import { Dialog } from './ui';

/** Step before a Sync/Applica read: only the schema names are read from the database, the user picks which ones to compare. */
export function SchemaPickDialog({ id, title, onPick, onClose }: { id: string; title: string; onPick: (schemas: string[]) => void; onClose: () => void }) {
  const [list, setList] = useState<SchemaView[]>();
  const [error, setError] = useState<string>();
  const [picked, setPicked] = useState(new Set<string>());
  useEffect(() => { core.schemas(id).then(setList, (e) => setError(errorText(e))); }, [id]);
  const toggle = (n: string, on: boolean) => setPicked((s) => { const x = new Set(s); if (on) x.add(n); else x.delete(n); return x; });
  const all = !!list?.length && list.every((s) => picked.has(s.name));
  return (
    <Dialog width={560} title={title} sub="Scegli gli schema da leggere: gli altri non vengono né letti né confrontati." onClose={onClose}
      footer={<>
        <span className="muted" role="status">{picked.size} di {list?.length ?? 0} schema</span>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>Annulla</button>
        <button className="btn primary" disabled={!picked.size} onClick={() => onPick([...picked])}>Leggi {picked.size} schema</button>
      </>}>
      {!list && !error && <div className="dlg-body muted" role="status">Leggo gli schema del database…</div>}
      {error && <div className="banner red" role="alert">{error}</div>}
      {list && (
        <div className="dlg-body">
          {!list.length && <div className="muted">Il database non ha schema.</div>}
          {list.length > 0 && <div className="sync-row"><button className="link" onClick={() => setPicked(all ? new Set() : new Set(list.map((s) => s.name)))}>{all ? 'Deseleziona tutti' : 'Seleziona tutti'}</button></div>}
          {list.map((s) => (
            <label key={s.name} className="schema-h" style={{ cursor: 'pointer' }}>
              <input type="checkbox" className="check schema-check" aria-label={`Leggi lo schema ${s.name}`} checked={picked.has(s.name)} onChange={(e) => toggle(s.name, e.target.checked)} />
              <span className="mono schema-name">{s.name}</span>
              <span className="meta">{s.db_tables} tabelle nel database · {s.project_tables} nel Progetto</span>
              {s.db_tables === 0 && s.project_tables > 0 && <span className="tag yellow">solo nel Progetto</span>}
            </label>
          ))}
        </div>
      )}
    </Dialog>
  );
}
