import { useEffect, useRef, useState, type ReactNode } from 'react';
import { ChevronDown, ChevronRight } from 'lucide-react';
import { schemaColor } from '../lib/model';
import { tr } from '../lib/lang';

/** A schema of a comparison: collapsible, with its counter and (when `onAll` is set) a checkbox that selects/deselects every item inside. */
export function SchemaSection({ schema, total, picked, onAll, children }: { schema: string; total: number; picked?: number; onAll?: (on: boolean) => void; children: ReactNode }) {
  const [open, setOpen] = useState(true);
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => { if (box.current && picked !== undefined) box.current.indeterminate = picked > 0 && picked < total; }, [picked, total]);
  return (
    <section aria-label={`Schema ${schema}`} className="schema">
      <div className="schema-h">
        {onAll && <input ref={box} type="checkbox" className="check schema-check" aria-label={tr(`Seleziona tutto lo schema ${schema}`, `Select the whole schema ${schema}`)} checked={picked === total && total > 0} disabled={total === 0} onChange={(e) => onAll(e.target.checked)} />}
        <button className="link schema-name" aria-expanded={open} aria-label={tr(`${open ? tr('Comprimi', 'Collapse') : tr('Espandi', 'Expand')} lo schema ${schema}`, `${open ? tr('Comprimi', 'Collapse') : tr('Espandi', 'Expand')} schema ${schema}`)} onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={16} /> : <ChevronRight size={16} />}<span className="mono">{schema}</span>
        </button>
        <span className="schema-dot" style={{ background: schemaColor(schema), marginLeft: 'auto' }} aria-hidden /><span className="meta" style={{ marginLeft: 0 }}>{onAll ? tr(`${picked}/${total} selezionate`, `${picked}/${total} selected`) : tr(`${total} differenze`, `${total} differences`)}</span>
      </div>
      <div hidden={!open}>{children}</div>
    </section>
  );
}
