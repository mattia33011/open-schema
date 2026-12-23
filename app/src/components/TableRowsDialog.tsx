import { useEffect, useState } from 'react';
import { core, errorText, type RowsView } from '../api/core';
import { csv } from '../lib/csv';
import { Dialog } from './ui';

export const DEFAULT_LIMIT = 5;

/** Reads some rows of a table from the database (READ ONLY): an optional SQL condition and a row limit (5 by default). */
export function TableRowsDialog({ id, schema, name, onClose }: { id: string; schema: string; name: string; onClose: () => void }) {
  const [filter, setFilter] = useState('');
  const [limit, setLimit] = useState(String(DEFAULT_LIMIT));
  const [data, setData] = useState<RowsView>();
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [copiedFor, setCopiedFor] = useState<RowsView>(); // a new read forgets it
  const copied = !!data && copiedFor === data;
  const n = Number(limit);
  const valid = Number.isInteger(n) && n >= 1 && n <= 1000;
  const read = async () => {
    if (!valid) return;
    setBusy(true);
    setError(undefined);
    try { setData(await core.tableRead(id, schema, name, filter, n)); } catch (e) { setData(undefined); setError(errorText(e)); } finally { setBusy(false); }
  };
  // The first read, with the defaults.
  // eslint-disable-next-line react-hooks/set-state-in-effect, react-hooks/exhaustive-deps
  useEffect(() => { void read(); }, []);
  return (
    <Dialog width={960} title={<>Dati di <span className="mono">{schema}.{name}</span></>} sub="Lettura dal database dell'ambiente, in sola lettura: niente viene modificato." onClose={onClose}
      footer={<>
        <span className="muted" role="status">{busy ? 'Lettura…' : data ? `${data.rows.length} righe${data.rows.length === n ? ` (limite ${n})` : ''}` : ''}</span>
        <span className="spacer" />
        {data && data.rows.length > 0 && <button className="btn" onClick={() => void navigator.clipboard.writeText(csv(data.columns, data.rows)).then(() => setCopiedFor(data), () => setError('Copia non riuscita'))}>{copied ? 'Copiato' : 'Copia come CSV'}</button>}
        <button className="btn" onClick={onClose}>Chiudi</button>
      </>}>
      <div className="dlg-body">
        <div style={{ display: 'flex', gap: 10, alignItems: 'end' }}>
          <label style={{ flex: 1 }}><div className="field-l">Filtro (condizione SQL, opzionale)</div>
            <input className="input mono" aria-label="Filtro" placeholder="status = 'open' AND total > 100" spellCheck={false} value={filter}
              onChange={(e) => setFilter(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && void read()} /></label>
          <label style={{ width: 90 }}><div className="field-l">Limite</div>
            <input className="input mono" type="number" min={1} max={1000} aria-label="Limite" value={limit} onChange={(e) => setLimit(e.target.value)} onKeyDown={(e) => e.key === 'Enter' && void read()} /></label>
          <button className="btn primary" disabled={busy || !valid} onClick={() => void read()}>Leggi</button>
        </div>
        {!valid && <div className="field-err" role="alert">Il limite è un numero da 1 a 1000.</div>}
        {error && <div className="banner red" role="alert" style={{ marginTop: 10 }}>{error}</div>}
        {data && (
          <div style={{ overflow: 'auto', maxHeight: '50vh', marginTop: 10 }} role="region" aria-label="Righe">
            <table className="data-grid">
              <thead><tr>{data.columns.map((c) => <th key={c} className="mono">{c}</th>)}</tr></thead>
              <tbody>
                {data.rows.map((r, i) => <tr key={i}>{r.map((v, j) => <td key={j} className="mono">{v === null ? <span className="faint">NULL</span> : v}</td>)}</tr>)}
                {!data.rows.length && <tr><td colSpan={data.columns.length} className="muted">Nessuna riga.</td></tr>}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </Dialog>
  );
}
