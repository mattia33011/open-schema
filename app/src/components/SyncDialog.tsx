import { useState } from 'react';
import type { ApplyResult } from '../api/bindings';
import { core, errorText, type CompareView } from '../api/core';
import { bySchema, clock, conflicts as conflictsOf, counters, defaultSelection, groups, ignorePath, items, label, seconds, syncChoice, type Pick } from '../lib/datasource';
import { ChangeRow } from './ChangeRow';
import { SchemaSection } from './SchemaSection';
import { useCompare } from './useCompare';
import { Dialog, Steps } from './ui';

const PICKS: [Pick, string][] = [['db', 'Prendi il DB'], ['project', 'Tieni il Progetto'], ['skip', 'Ignora per ora']];

/** Sync (SPEC §5.4, screen 02): choose what to take from the database into the Project. */
export function SyncDialog({ id, schemas, project, onClose, onImported }: { id: string; schemas: string[]; project: string; onClose: () => void; onImported: (r: ApplyResult) => void }) {
  const [selected, setSelected] = useState(new Set<string>());
  const [picks, setPicks] = useState<Record<string, Pick>>({});
  const [split, setSplit] = useState(new Set<string>());
  const [ignored, setIgnored] = useState(new Set<string>());
  const [busy, setBusy] = useState(false);
  const { cv, error, setError, at } = useCompare(id, schemas, (v: CompareView) => { setSelected(defaultSelection(v.changes, 'db', v.first)); setPicks({}); setSplit(new Set()); setIgnored(new Set()); });

  const toggle = (set: Set<string>, k: string, on: boolean) => { const n = new Set(set); if (on) n.add(k); else n.delete(k); return n; };
  const list = cv ? items(cv.changes, 'db') : [];
  const clashes = cv ? conflictsOf(cv.changes) : [];
  const choice = cv ? syncChoice(cv.changes, selected, picks, split, ignored) : undefined;
  const n = choice?.import.length ?? 0;
  const allOn = list.length > 0 && list.every((c) => selected.has(c.id) || ignored.has(c.id));
  const count = cv ? counters(cv.changes, 'db') : undefined;

  // "Ignora sempre": the path goes to the local ignore list of this datasource, the item leaves the import.
  const ignore = (c: (typeof list)[number]) => (
    <button className="link" aria-label={`${ignored.has(c.id) ? 'Non ignorare' : 'Ignora sempre'} ${label(c)}`} onClick={() => { setIgnored(toggle(ignored, c.id, !ignored.has(c.id))); setSelected(toggle(selected, c.id, false)); }}>
      {ignored.has(c.id) ? 'Non ignorare' : 'Ignora sempre'}
    </button>
  );
  const rename = (c: (typeof list)[number]) => c.rename?.proposed && (
    <span className="seg" role="group" aria-label={`È un rename? ${label(c)}`}>
      <button className={split.has(c.id) ? '' : 'on'} aria-pressed={!split.has(c.id)} onClick={() => setSplit(toggle(split, c.id, false))}>Rename da {c.rename!.from}</button>
      <button className={split.has(c.id) ? 'on' : ''} aria-pressed={split.has(c.id)} onClick={() => setSplit(toggle(split, c.id, true))}>No, sono due oggetti</button>
    </span>
  );

  const run = async () => {
    if (!choice) return;
    setBusy(true);
    try {
      onImported(await core.syncImport(choice, cv!.changes.filter((c) => ignored.has(c.id)).map(ignorePath)));
      onClose();
    } catch (e) { setError(errorText(e)); setBusy(false); }
  };

  return (
    <Dialog width={880} title="Sincronizza dal datasource" onClose={onClose}
      sub={<>{cv && <>Differenze tra il database <b>{cv.database}</b> (PostgreSQL {cv.version}) e il Progetto <b>{project}</b>. Seleziona cosa importare nel Progetto.</>}
        <Steps labels={['Direzione', 'Scegli gli oggetti', 'Importa']} current={1} route={cv && <>{cv.database} → {project}</>} /></>}
      footer={<>
        <span className="muted" role="status">{n} di {list.length + clashes.length} selezionate</span>
        <span className="faint"> · cambia solo il Progetto</span>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>Annulla</button>
        <button className="btn primary" disabled={busy || !cv || (n === 0 && !choice?.keep_project.length && !ignored.size)} onClick={run}>Importa {n} {n === 1 ? 'modifica' : 'modifiche'}</button>
      </>}>
      {!cv && !error && <div className="dlg-body muted" role="status">Leggo il database…</div>}
      {error && <div className="banner red" role="alert">{error}</div>}
      {cv && count && (
        <>
          <div className="sync-row" style={{ padding: '10px 20px 0' }}>
            <span className="chip add">+ {count.added} aggiunte</span><span className="chip del">− {count.removed} rimosse</span><span className="chip mod">~ {count.changed} modificate</span>
            {count.conflicts > 0 && <span className="chip mod">! {count.conflicts} conflitti</span>}
            <span className="meta mono" style={{ marginLeft: 'auto' }}>Letto alle {clock(at)} · {seconds(cv.ms)}</span>
            <button className="link" onClick={() => setSelected(allOn ? new Set() : new Set(list.filter((c) => !ignored.has(c.id)).map((c) => c.id)))}>{allOn ? 'Deseleziona tutto' : 'Seleziona tutto'}</button>
          </div>
          {cv.first && <div className="banner">Prima sincronizzazione: non c’è ancora una base di confronto. Le rimozioni non sono preselezionate.</div>}
          {cv.warnings.map((w) => <div key={w} className="banner" role="status">{w}</div>)}
          <div className="dlg-body">
            {!list.length && !clashes.length && <div className="muted">Il Progetto e il database coincidono.</div>}
            {bySchema(list).map((sc) => {
              const ids = sc.changes.filter((c) => !ignored.has(c.id)).map((c) => c.id);
              const picked = ids.filter((i) => selected.has(i)).length;
              return (
                <SchemaSection key={sc.schema} schema={sc.schema} total={ids.length} picked={picked}
                  onAll={(on) => setSelected((cur) => { const n = new Set(cur); for (const i of ids) { if (on) n.add(i); else n.delete(i); } return n; })}>
                  {groups(sc.changes, 'db').map((g) => (
                    <section key={g.key} aria-label={g.title}>
                      <div className="group-h">{g.title}</div>
                      {g.hint && <div className="muted" style={{ fontSize: 11.5, marginBottom: 6 }}>{g.hint}</div>}
                      {g.changes.map((c) => (
                        <ChangeRow key={c.id} c={c} s="db" full={!g.key.startsWith('table:')} checked={selected.has(c.id)} disabled={ignored.has(c.id)} reason={ignored.has(c.id) ? 'ignorato' : null}
                          onCheck={(on) => setSelected(toggle(selected, c.id, on))}>{rename(c)}{ignore(c)}</ChangeRow>
                      ))}
                    </section>
                  ))}
                </SchemaSection>
              );
            })}
            {clashes.length > 0 && (
              <section aria-label="Conflitti">
                <div className="group-h">Conflitti</div>
                <div className="muted" style={{ fontSize: 11.5, marginBottom: 6 }}>Cambiati sia nel Progetto sia nel database dall’ultimo allineamento.</div>
                {clashes.map((c) => (
                  <div key={c.id} className="item">
                    <ChangeRow c={c} s="db" reason={ignored.has(c.id) ? 'ignorato' : null}>{ignore(c)}</ChangeRow>
                    <div className="seg" role="group" aria-label={`Scelta per ${label(c)}`} style={{ margin: '0 0 8px 28px', width: 'fit-content' }}>
                      {PICKS.map(([p, text]) => {
                        const on = (picks[c.id] ?? 'skip') === p;
                        return <button key={p} className={on ? 'on' : ''} aria-pressed={on} onClick={() => setPicks({ ...picks, [c.id]: p })}>{text}</button>;
                      })}
                    </div>
                  </div>
                ))}
              </section>
            )}
          </div>
        </>
      )}
    </Dialog>
  );
}
