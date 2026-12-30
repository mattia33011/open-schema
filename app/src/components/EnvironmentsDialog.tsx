import { useState } from 'react';
import { Plus, Trash2 } from 'lucide-react';
import type { Dialect } from '../api/bindings';
import { core, errorText, type DatasourcesView, type EnvEdit } from '../api/core';
import { ENV_COLORS, envDot, envError, linkable, linkOnce } from '../lib/datasource';
import { tr } from '../lib/lang';
import { Dialog, Select } from './ui';

/** The palette, plus the colour in use when the file has another one. */
const colorsWith = (now: string): [string, string][] => (ENV_COLORS().some(([c]) => c === now) ? ENV_COLORS() : [[now, now.startsWith('#') ? now : tr('Automatico', 'Automatic')], ...ENV_COLORS()]);

/** The environments of the Project: name, colour, protection, and which datasource each one uses on this computer. */
export function EnvironmentsDialog({ view, project, onChange, onDatasources, onClose }: { view: DatasourcesView; project: Dialect; onChange: (v: DatasourcesView, renamed: Record<string, string>) => void; onDatasources: () => void; onClose: () => void }) {
  const [rows, setRows] = useState<EnvEdit[]>(() => view.environments.map((e) => ({ ...e, previous: e.name })));
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const set = (i: number, change: Partial<EnvEdit>) => { setError(undefined); setRows(rows.map((r, j) => (j === i ? { ...r, ...change } : r))); };
  const save = async () => {
    const bad = envError(rows);
    if (bad) return setError(bad);
    setBusy(true);
    const envs = rows.map(({ name, color, protected: p, datasource }) => ({ name: name.trim(), color, protected: p, datasource }));
    try { onChange(await core.envsSave(envs), Object.fromEntries(rows.flatMap((r, i) => (r.previous ? [[r.previous, envs[i].name]] : [])))); onClose(); } catch (e) { setError(errorText(e)); setBusy(false); }
  };
  return (
    <Dialog width={860} title={tr('Ambienti', 'Environments')} onClose={onClose}
      sub={tr('Nome, colore e protezione sono nel Progetto, uguali per tutti. Il datasource collegato resta sul tuo computer.', 'Name, color and protection are in the Project, the same for everyone. The connected datasource stays on your computer.')}
      footer={<>
        <button className="btn" onClick={onDatasources}>Datasource…</button>
        <span className="spacer" />
        {error && <span className="field-err" role="alert" style={{ margin: 0 }}>{error}</span>}
        <button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className="btn primary" disabled={busy} onClick={() => void save()}>{tr('Salva', 'Save')}</button>
      </>}>
      <div className="envs">
        <div className="envs-row envs-h" aria-hidden><span>{tr('Colore', 'Color')}</span><span>{tr('Nome', 'Name')}</span><span>Datasource</span><span>{tr('Protetto', 'Protected')}</span><span /></div>
        <div role="list" aria-label={tr('Ambienti', 'Environments')}>
          {rows.map((r, i) => (
            <div key={i} role="listitem" className="envs-row">
              <Select label={tr('Colore di {0}', 'Color of {0}', r.name)} className="input" value={envDot(r)} onChange={(color) => set(i, { color })} style={{ width: '100%' }}
                options={colorsWith(envDot(r)).map(([color, name]) => ({ value: color, label: <span className="envs-swatch"><span style={{ background: color }} aria-hidden />{name}</span> }))} />
              <input className="input" aria-label={tr('Nome dell\'ambiente {0}', 'Name of environment {0}', i + 1)} autoFocus={!r.previous} spellCheck={false} placeholder="staging" value={r.name} onChange={(e) => set(i, { name: e.target.value })} />
              <Select label={tr('Datasource per {0}', 'Datasource for {0}', r.name)} className="input" value={r.datasource ?? ''} options={[{ value: '', label: tr('(nessuno)', '(none)') }, ...linkable(view.datasources, project, r.datasource).map((d) => ({ value: d.id, label: d.name || d.id }))]}
                onChange={(v) => { setError(undefined); setRows(linkOnce(rows, i, v || null)); }} style={{ width: '100%' }} />
              <input type="checkbox" className="check" aria-label={tr('{0} protetto', '{0} protected', r.name)} checked={r.protected} onChange={(e) => set(i, { protected: e.target.checked })} />
              <button className="icon-btn" aria-label={tr('Togli l\'ambiente {0}', 'Remove environment {0}', r.name)} title={tr('Togli l\'ambiente (il database non viene toccato)', 'Remove the environment (the database is not touched)')} disabled={rows.length === 1} onClick={() => { setError(undefined); setRows(rows.filter((_, j) => j !== i)); }}><Trash2 size={14} /></button>
            </div>
          ))}
        </div>
        <button className="btn envs-add" onClick={() => setRows([...rows, { previous: null, name: '', color: ENV_COLORS()[rows.length % ENV_COLORS().length][0], protected: false, datasource: null }])}><Plus size={13} />{tr('Aggiungi ambiente', 'Add environment')}</button>
        <p className="muted envs-note">{tr('Su un ambiente protetto devi scrivere il nome del database prima di applicare modifiche.', 'On a protected environment you type the name of the database before applying changes.')}</p>
      </div>
    </Dialog>
  );
}
