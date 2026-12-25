import { useEffect, useState } from 'react';
import { core, errorText, type SchemaView } from '../api/core';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

/** Step before a Sync/Applica read: only the schema names are read from the database, the user picks which ones to compare. */
export function SchemaPickDialog({ id, title, onPick, onClose }: { id: string; title: string; onPick: (schemas: string[]) => void; onClose: () => void }) {
  const [list, setList] = useState<SchemaView[]>();
  const [error, setError] = useState<string>();
  const [picked, setPicked] = useState(new Set<string>());
  useEffect(() => { core.schemas(id).then(setList, (e) => setError(errorText(e))); }, [id]);
  const toggle = (n: string, on: boolean) => setPicked((s) => { const x = new Set(s); if (on) x.add(n); else x.delete(n); return x; });
  const all = !!list?.length && list.every((s) => picked.has(s.name));
  return (
    <Dialog width={560} title={title} sub={tr('Scegli gli schema da leggere: gli altri non vengono né letti né confrontati.', 'Choose the schemas to read: the others are neither read nor compared.')} onClose={onClose}
      footer={<>
        <span className="muted" role="status">{picked.size}{tr(' di ', ' of ')}{list?.length ?? 0}{tr(' schema', ' schemas')}</span>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className="btn primary" disabled={!picked.size} onClick={() => onPick([...picked])}>{tr('Leggi ', 'Read ')}{picked.size}{tr(' schema', ' schemas')}</button>
      </>}>
      {!list && !error && <div className="dlg-body muted" role="status">{tr('Leggo gli schema del database…', 'Reading the database schemas…')}</div>}
      {error && <div className="banner red" role="alert">{error}</div>}
      {list && (
        <div className="dlg-body">
          {!list.length && <div className="muted">{tr('Il database non ha schema.', 'The database has no schemas.')}</div>}
          {list.length > 0 && <div className="sync-row"><button className="link" onClick={() => setPicked(all ? new Set() : new Set(list.map((s) => s.name)))}>{all ? tr('Deseleziona tutti', 'Deselect all') : tr('Seleziona tutti', 'Select all')}</button></div>}
          {list.map((s) => (
            <label key={s.name} className="schema-h" style={{ cursor: 'pointer' }}>
              <input type="checkbox" className="check schema-check" aria-label={tr(`Leggi lo schema ${s.name}`, `Read schema ${s.name}`)} checked={picked.has(s.name)} onChange={(e) => toggle(s.name, e.target.checked)} />
              <span className="mono schema-name">{s.name}</span>
              <span className="meta">{s.db_tables}{tr(' tabelle nel database · ', ' tables in the database · ')}{s.project_tables}{tr(' nel Progetto', ' in the Project')}</span>
              {s.db_tables === 0 && s.project_tables > 0 && <span className="tag yellow">{tr('solo nel Progetto', 'only in the Project')}</span>}
            </label>
          ))}
        </div>
      )}
    </Dialog>
  );
}
