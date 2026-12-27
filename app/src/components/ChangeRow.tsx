import { useState, type ReactNode } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import type { CompareChange } from '../api/bindings';
import { label, sign, SIGN_CLASS, type Source } from '../lib/datasource';
import { tr } from '../lib/lang';

/** The two texts of an item, side by side (absent = "assente"). */
export function SqlPair({ c }: { c: CompareChange }) {
  return (
    <div className="sql-pair mono">
      {([[tr('Progetto', 'Project'), c.project], ['Database', c.db]] as const).map(([name, sql]) => (
        <div key={name}>
          <div className="faint" style={{ fontSize: 10.5, marginBottom: 3 }}>{name}</div>
          <pre aria-label={name} className={sql === null ? 'faint' : ''}>{sql ?? tr('assente', 'missing')}</pre>
        </div>
      ))}
    </div>
  );
}

/** One item of a comparison: optional checkbox, sign, label, expandable SQL. `children` go after the label (controls). */
export function ChangeRow({ c, s, full, checked, onCheck, disabled, reason, children }: {
  c: CompareChange; s: Source; full?: boolean; checked?: boolean; onCheck?: (on: boolean) => void; disabled?: boolean; reason?: string | null; children?: ReactNode;
}) {
  const [open, setOpen] = useState(false);
  const g = sign(c, s), name = label(c, full);
  return (
    <div className="item">
      <div className="sync-row">
        {onCheck && <input type="checkbox" className="check" aria-label={tr('Seleziona {0}', 'Select {0}', name)} checked={!!checked} disabled={disabled} onChange={(e) => onCheck(e.target.checked)} />}
        <span className={`sign ${SIGN_CLASS[g]}`} aria-hidden>{g}</span>
        <button className="link" style={{ color: 'var(--text)' }} aria-expanded={open} aria-label={tr('Dettaglio {0}', 'Details of {0}', name)} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}<span className="mono">{name}</span>
        </button>
        {c.maybe_same && <span className="tag yellow" title={tr('Il database riscrive le viste a modo suo: confronta i due testi prima di applicarla', 'The database writes views in its own way: compare the two texts before applying it')}>{tr('può essere la stessa', 'may be the same')}</span>}
        {reason && <span className="tag yellow">{reason}</span>}
        <span className="meta">{children}</span>
      </div>
      {open && <SqlPair c={c} />}
    </div>
  );
}
