import { useState } from 'react';
import type { ApplyResult, DialectInfo } from '../api/bindings';
import { core, errorText, type CompareView } from '../api/core';
import { bySchema, clock, conflicts as conflictsOf, counters, defaultSelection, groups, ignorePath, items, label, seconds, syncChoice, type Pick } from '../lib/datasource';
import { ChangeRow } from './ChangeRow';
import { SchemaSection } from './SchemaSection';
import { useCompare } from './useCompare';
import { Dialog, Steps } from './ui';
import { tr } from '../lib/lang';

const PICKS = (): [Pick, string][] => [['db', tr('Prendi il DB', 'Take the DB')], ['project', tr('Tieni il Progetto', 'Keep the Project')], ['skip', tr('Ignora per ora', 'Ignore for now')]];

/** Sync (SPEC §5.4, screen 02): choose what to take from the database into the Project. */
export function SyncDialog({ id, dialect, schemas, project, onClose, onImported }: { id: string; dialect: DialectInfo; schemas: string[]; project: string; onClose: () => void; onImported: (r: ApplyResult) => void }) {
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
    <button className="link" aria-label={`${ignored.has(c.id) ? tr('Non ignorare', 'Don\'t ignore') : tr('Ignora sempre', 'Always ignore')} ${label(c)}`} onClick={() => { setIgnored(toggle(ignored, c.id, !ignored.has(c.id))); setSelected(toggle(selected, c.id, false)); }}>
      {ignored.has(c.id) ? tr('Non ignorare', 'Don\'t ignore') : tr('Ignora sempre', 'Always ignore')}
    </button>
  );
  const rename = (c: (typeof list)[number]) => c.rename?.proposed && (
    <span className="seg" role="group" aria-label={tr('È un rename? {0}', 'Is it a rename? {0}', label(c))}>
      <button className={split.has(c.id) ? '' : 'on'} aria-pressed={!split.has(c.id)} onClick={() => setSplit(toggle(split, c.id, false))}>{tr('Rename da ', 'Renamed from ')}{c.rename!.from}</button>
      <button className={split.has(c.id) ? 'on' : ''} aria-pressed={split.has(c.id)} onClick={() => setSplit(toggle(split, c.id, true))}>{tr('No, sono due oggetti', 'No, they are two objects')}</button>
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
    <Dialog width={880} title={tr('Sincronizza dal datasource', 'Synchronize from the datasource')} onClose={onClose}
      sub={<>{cv && <>{tr('Differenze tra il database ', 'Differences between the database ')}<b>{cv.database}</b> ({dialect.label} {cv.version}{tr(') e il Progetto ', ') and the Project ')}<b>{project}</b>{tr('. Seleziona cosa importare nel Progetto.', '. Select what to import into the Project.')}</>}
        <Steps labels={[tr('Direzione', 'Direction'), tr('Scegli gli oggetti', 'Choose the objects'), tr('Importa', 'Import')]} current={1} route={cv && <>{cv.database} → {project}</>} /></>}
      footer={<>
        <span className="muted" role="status">{n}{tr(' di ', ' of ')}{list.length + clashes.length}{tr(' selezionate', ' selected')}</span>
        <span className="faint">{tr(' · cambia solo il Progetto', ' · only the Project changes')}</span>
        <span className="spacer" />
        <button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className="btn primary" disabled={busy || !cv || (n === 0 && !choice?.keep_project.length && !ignored.size)} onClick={run}>{tr('Importa ', 'Import ')}{n} {n === 1 ? tr('modifica', 'change') : tr('modifiche', 'changes')}</button>
      </>}>
      {!cv && !error && <div className="dlg-body muted" role="status">{tr('Leggo il database…', 'Reading the database…')}</div>}
      {error && <div className="banner red" role="alert">{error}</div>}
      {cv && count && (
        <>
          <div className="sync-row" style={{ padding: '10px 20px 0' }}>
            <span className="chip add">+ {count.added}{tr(' aggiunte', ' added')}</span><span className="chip del">− {count.removed}{tr(' rimosse', ' removed')}</span><span className="chip mod">~ {count.changed}{tr(' modificate', ' changed')}</span>
            {count.conflicts > 0 && <span className="chip mod">! {count.conflicts}{tr(' conflitti', ' conflicts')}</span>}
            <span className="meta mono" style={{ marginLeft: 'auto' }}>{tr('Letto alle ', 'Read at ')}{clock(at)} · {seconds(cv.ms)}</span>
            <button className="link" onClick={() => setSelected(allOn ? new Set() : new Set(list.filter((c) => !ignored.has(c.id)).map((c) => c.id)))}>{allOn ? tr('Deseleziona tutto', 'Deselect all') : tr('Seleziona tutto', 'Select all')}</button>
          </div>
          {cv.first && <div className="banner">{tr('Prima sincronizzazione: non c’è ancora una base di confronto. Le rimozioni non sono preselezionate.', 'First synchronization: there is no baseline to compare with yet. Removals are not preselected.')}</div>}
          {cv.first && !!cv.commented && <div className="banner" role="note">{tr('Tabelle con commenti -- nel testo del database: {0}. Non vengono importati: i commenti del Progetto si scrivono qui.', 'Tables with -- comments in the text of the database: {0}. They are not imported: the comments of the Project are written here.', cv.commented)}</div>}
          {cv.warnings.map((w) => <div key={w} className="banner" role="status">{w}</div>)}
          <div className="dlg-body">
            {!list.length && !clashes.length && <div className="muted">{tr('Il Progetto e il database coincidono.', 'The Project and the database match.')}</div>}
            {bySchema(list).map((sc) => {
              const ids = sc.changes.filter((c) => !ignored.has(c.id)).map((c) => c.id);
              const picked = ids.filter((i) => selected.has(i)).length;
              return (
                <SchemaSection key={sc.schema} plain={!dialect.capabilities.schemas} schema={sc.schema} total={ids.length} picked={picked}
                  onAll={(on) => setSelected((cur) => { const n = new Set(cur); for (const i of ids) { if (on) n.add(i); else n.delete(i); } return n; })}>
                  {groups(sc.changes, 'db').map((g) => (
                    <section key={g.key} aria-label={g.title}>
                      <div className="group-h">{g.title}</div>
                      {g.hint && <div className="muted" style={{ fontSize: 11.5, marginBottom: 6 }}>{g.hint}</div>}
                      {g.changes.map((c) => (
                        <ChangeRow key={c.id} c={c} s="db" full={!g.key.startsWith('table:')} checked={selected.has(c.id)} disabled={ignored.has(c.id)} reason={ignored.has(c.id) ? tr('ignorato', 'ignored') : null}
                          onCheck={(on) => setSelected(toggle(selected, c.id, on))}>{rename(c)}{ignore(c)}</ChangeRow>
                      ))}
                    </section>
                  ))}
                </SchemaSection>
              );
            })}
            {clashes.length > 0 && (
              <section aria-label={tr('Conflitti', 'Conflicts')}>
                <div className="group-h">{tr('Conflitti', 'Conflicts')}</div>
                <div className="muted" style={{ fontSize: 11.5, marginBottom: 6 }}>{tr('Cambiati sia nel Progetto sia nel database dall’ultimo allineamento.', 'Changed both in the Project and in the database since they were last aligned.')}</div>
                {clashes.map((c) => (
                  <div key={c.id} className="item">
                    <ChangeRow c={c} s="db" reason={ignored.has(c.id) ? tr('ignorato', 'ignored') : null}>{ignore(c)}</ChangeRow>
                    <div className="seg" role="group" aria-label={tr('Scelta per {0}', 'Choice for {0}', label(c))} style={{ margin: '0 0 8px 28px', width: 'fit-content' }}>
                      {PICKS().map(([p, text]) => {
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
