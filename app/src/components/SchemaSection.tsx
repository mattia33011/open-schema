import { useEffect, useRef, useState, type ReactNode } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { schemaColor } from '../lib/model';
import { tr } from '../lib/lang';

/** A schema of a comparison: collapsible, with its counter and (when `onAll` is set) a checkbox that selects/deselects every item inside. `plain`: the database has no schemas, only the items are shown. */
export function SchemaSection({ plain, schema, total, picked, onAll, disabled, children }: { plain?: boolean; schema: string; total: number; picked?: number; onAll?: (on: boolean) => void; disabled?: boolean; children: ReactNode }) {
  const [open, setOpen] = useState(true);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => { if (box.current && picked !== undefined) box.current.indeterminate = picked > 0 && picked < total; }, [picked, total]);
  if (plain) return <>{children}</>;
  return (
    <section aria-label={`Schema ${schema}`} className="schema">
      <div className="schema-h">
        {onAll && <input ref={box} type="checkbox" className="check schema-check" aria-label={tr('Seleziona tutto lo schema {0}', 'Select the whole schema {0}', schema)} checked={picked === total && total > 0} disabled={disabled || total === 0} onChange={(e) => onAll(e.target.checked)} />}
        <button className="link schema-name" aria-expanded={open} aria-label={tr('{0} lo schema {1}', '{0} schema {1}', open ? tr('Comprimi', 'Collapse') : tr('Espandi', 'Expand'), schema)} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}<span className="mono">{schema}</span>
        </button>
        <span className="schema-dot" style={{ background: schemaColor(schema), marginLeft: 'auto' }} aria-hidden /><span className="meta" style={{ marginLeft: 0 }}>{onAll ? tr('{0}/{1} selezionate', '{0}/{1} selected', picked ?? 0, total) : tr('{0} differenze', '{0} differences', total)}</span>
      </div>
      <div hidden={!open}>{children}</div>
    </section>
  );
}
