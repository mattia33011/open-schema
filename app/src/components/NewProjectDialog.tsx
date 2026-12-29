import { useState } from 'react';
import type { Dialect, DialectInfo } from '../api/bindings';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

/** "Nuovo Progetto": the database it is for, chosen once; the folder comes next. */
export function NewProjectDialog({ dialects, onCreate, onClose }: { dialects: DialectInfo[]; onCreate: (d: Dialect) => void; onClose: () => void }) {
  const [picked, setPicked] = useState<Dialect>();
  const dialect = picked ?? dialects[0]?.id;
  return (
    <Dialog width={460} title={tr('Nuovo Progetto', 'New Project')} sub={tr('Per quale database? La scelta resta fissa per tutto il Progetto.', 'For which database? The choice is fixed for the whole Project.')} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className="btn primary" autoFocus disabled={!dialect} onClick={() => onCreate(dialect)}>{tr('Scegli la cartella…', 'Choose the folder…')}</button></>}>
      <div className="dlg-body" role="radiogroup" aria-label="Database">
        {dialects.map((d) => (
          <label key={d.id} className="sync-row" style={{ cursor: 'pointer' }}>
            <input type="radio" name="dialect" checked={d.id === dialect} onChange={() => setPicked(d.id)} />{d.label}
          </label>
        ))}
      </div>
    </Dialog>
  );
}
