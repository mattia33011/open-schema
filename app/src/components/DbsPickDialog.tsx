import { useState } from 'react';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

/** After a clone with no open-schema Project: which of the DbSchema models found in the repository to import. */
export function DbsPickDialog({ root, files, busy, onImport, onClose }: { root: string; files: string[]; busy: boolean; onImport: (files: string[]) => void; onClose: () => void }) {
  const [picked, setPicked] = useState(new Set(files));
  const rel = (f: string) => (f.startsWith(root) ? f.slice(root.length).replace(/^[\\/]+/, '') : f);
  const all = picked.size === files.length;
  return (
    <Dialog width={640} title={tr('Importa modelli DbSchema', 'Import DbSchema models')} onClose={onClose}
      sub={<>{tr('Il repository non contiene un Progetto open-schema, ma ', 'The repository does not hold an open-schema Project, but ')}{files.length === 1 ? tr('un modello DbSchema', 'one DbSchema model') : tr(`${files.length} modelli DbSchema`, `${files.length} DbSchema models`)}{tr('. Scegli quali importare: ognuno diventa un Progetto.', '. Choose which ones to import: each becomes a Project.')}</>}
      footer={<>
        <span className="muted" role="status">{picked.size}{tr(' di ', ' of ')}{files.length}{tr(' selezionati', ' selected')}</span>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>{tr('Non importare', 'Don\'t import')}</button>
        <button className="btn primary" disabled={busy || !picked.size} onClick={() => onImport(files.filter((f) => picked.has(f)))}>{tr('Importa ', 'Import ')}{picked.size} {picked.size === 1 ? tr('modello', 'model') : tr('modelli', 'models')}</button>
      </>}>
      <div className="dlg-body">
        <div className="sync-row"><button className="link" onClick={() => setPicked(all ? new Set() : new Set(files))}>{all ? tr('Deseleziona tutti', 'Deselect all') : tr('Seleziona tutti', 'Select all')}</button></div>
        {files.map((f) => (
          <label key={f} className="sync-row" style={{ cursor: 'pointer' }}>
            <input type="checkbox" className="check" aria-label={tr(`Importa ${rel(f)}`, `Import ${rel(f)}`)} checked={picked.has(f)}
              onChange={(e) => setPicked((s) => { const n = new Set(s); if (e.target.checked) n.add(f); else n.delete(f); return n; })} />
            <span className="mono">{rel(f)}</span>
          </label>
        ))}
      </div>
    </Dialog>
  );
}
