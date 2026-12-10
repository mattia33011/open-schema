import { useState } from 'react';
import { Dialog } from './ui';

/** After a clone with no open-schema Project: which of the DbSchema models found in the repository to import. */
export function DbsPickDialog({ root, files, busy, onImport, onClose }: { root: string; files: string[]; busy: boolean; onImport: (files: string[]) => void; onClose: () => void }) {
  const [picked, setPicked] = useState(new Set(files));
  const rel = (f: string) => (f.startsWith(root) ? f.slice(root.length).replace(/^[\\/]+/, '') : f);
  const all = picked.size === files.length;
  return (
    <Dialog width={640} title="Importa modelli DbSchema" onClose={onClose}
      sub={<>Il repository non contiene un Progetto open-schema, ma {files.length === 1 ? 'un modello DbSchema' : `${files.length} modelli DbSchema`}. Scegli quali importare: ognuno diventa un Progetto.</>}
      footer={<>
        <span className="muted" role="status">{picked.size} di {files.length} selezionati</span>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>Non importare</button>
        <button className="btn primary" disabled={busy || !picked.size} onClick={() => onImport(files.filter((f) => picked.has(f)))}>Importa {picked.size} {picked.size === 1 ? 'modello' : 'modelli'}</button>
      </>}>
      <div className="dlg-body">
        <div className="sync-row"><button className="link" onClick={() => setPicked(all ? new Set() : new Set(files))}>{all ? 'Deseleziona tutti' : 'Seleziona tutti'}</button></div>
        {files.map((f) => (
          <label key={f} className="sync-row" style={{ cursor: 'pointer' }}>
            <input type="checkbox" className="check" aria-label={`Importa ${rel(f)}`} checked={picked.has(f)}
              onChange={(e) => setPicked((s) => { const n = new Set(s); if (e.target.checked) n.add(f); else n.delete(f); return n; })} />
            <span className="mono">{rel(f)}</span>
          </label>
        ))}
      </div>
    </Dialog>
  );
}
