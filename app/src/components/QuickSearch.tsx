import { useState } from 'react';
import { Columns3, Search, Table2 } from 'lucide-react';
import type { Table } from '../api/bindings';
import { searchTables, type Hit } from '../lib/model';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

/** Ctrl+K: jump to a table or column by name. */
export function QuickSearch({ tables, onPick, onClose }: { tables: Table[]; onPick: (h: Hit) => void; onClose: () => void }) {
  const [q, setQ] = useState('');
  const [i, setI] = useState(0);
  const hits = searchTables(tables, q);
  const pick = (h?: Hit) => { if (h) { onPick(h); onClose(); } };
  return (
    <Dialog width={520} title={<><Search size={15} />{tr('Vai a', 'Go to')}</>} onClose={onClose}>
      <div style={{ padding: '10px 16px 14px' }}>
        <input className="input" autoFocus aria-label={tr('Cerca tabelle e colonne', 'Search tables and columns')} placeholder={tr('Tabella o colonna…', 'Table or column…')} value={q}
          onChange={(e) => { setQ(e.target.value); setI(0); }}
          onKeyDown={(e) => {
            if (e.key === 'ArrowDown') { e.preventDefault(); setI((x) => Math.min(x + 1, hits.length - 1)); }
            if (e.key === 'ArrowUp') { e.preventDefault(); setI((x) => Math.max(x - 1, 0)); }
            if (e.key === 'Enter') { e.preventDefault(); pick(hits[i]); }
          }} />
        <ul role="listbox" aria-label={tr('Risultati', 'Results')} style={{ listStyle: 'none', margin: '10px 0 0', padding: 0, maxHeight: '50vh', overflow: 'auto' }}>
          {hits.map((h, j) => (
            <li key={h.label} role="option" aria-selected={j === i}>
              <button className={`tree-row${j === i ? ' on' : ''}`} style={{ width: '100%' }} onMouseEnter={() => setI(j)} onClick={() => pick(h)}>
                {h.column ? <Columns3 size={13} /> : <Table2 size={13} />}<span className="mono grow">{h.label}</span>
              </button>
            </li>
          ))}
          {q.trim() && !hits.length && <li className="faint" style={{ padding: '6px 8px' }}>{tr('Nessun risultato', 'No results')}</li>}
        </ul>
      </div>
    </Dialog>
  );
}
