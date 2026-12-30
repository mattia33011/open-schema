import { useEffect, useRef, useState } from 'react';
import { AlertTriangle, Copy } from 'lucide-react';
import type { ApplyChoices, ApplyResult, Check, DialectInfo, PlanOptions } from '../api/bindings';
import { core, errorText, type ApplyView, type CompareView, type PlanView } from '../api/core';
import { backupPath, blocking, bySchema, canRun, conflicts as conflictsOf, defaultSelection, destructiveItems, destructiveSteps, duration, groups, inputsKey, itemLabel, items, label, outcomeRows, outcomeSummary, phaseLabel, planSelection, scriptLines, size, STATUS_LABEL, tableNotes, undone, type Pick } from '../lib/datasource';
import { ChangeRow } from './ChangeRow';
import { PlanNotes } from './PlanNotes';
import { SchemaSection } from './SchemaSection';
import { TableRowsDialog } from './TableRowsDialog';
import { useCompare } from './useCompare';
import { Dialog, Sql, Steps } from './ui';
import { count, tr } from '../lib/lang';

const OPTIONS = (): [keyof ApplyChoices, string][] => [['single_transaction', tr('Esegui in un’unica transazione', 'Run in a single transaction')], ['concurrently', 'CREATE INDEX CONCURRENTLY'], ['not_valid', tr('Vincoli NOT VALID + VALIDATE', 'NOT VALID constraints + VALIDATE')]];

/** Applica (SPEC §5.5, screens 03 and 03b): choose, read the DDL script, confirm, run, see the outcome. */
export function ApplyDialog({ id, dialect, schemas, onClose, onImported, onNotice }: { id: string; dialect: DialectInfo; schemas: string[]; onClose: () => void; onImported: (r: ApplyResult) => void; onNotice: (m: string) => void }) {
  const [selected, setSelected] = useState(new Set<string>());
  const [picks, setPicks] = useState<Record<string, Pick>>({});
  const [options, setOptions] = useState<PlanOptions>({ single_transaction: true, concurrently: false, not_valid: false, backup: true });
  const [pv, setPv] = useState<PlanView>();
  const [typed, setTyped] = useState('');
  const [confirmedFor, setConfirmedFor] = useState('');
  const [result, setResult] = useState<ApplyView>();
  const [busy, setBusy] = useState(false);
  // Inputs of the plan on screen: while they differ from the current ones a new plan is being
  // built, and Esegui waits, so what runs is always what is shown.
  const [builtFor, setBuiltFor] = useState('');
  const [copied, setCopied] = useState(false);
  // Why the last run did not start. The plan is used up: it is built again, and the reason stays.
  const [refused, setRefused] = useState<string>();
  const [again, setAgain] = useState(0);
  const [reading, setReading] = useState<Check>();
  const choices = OPTIONS().filter(([k]) => dialect.capabilities.apply[k]);
  const seq = useRef(0), settled = useRef(false);
  const { cv, error, setError, reload } = useCompare(id, schemas, (v: CompareView) => {
    settled.current = false;
    setSelected(defaultSelection(v.changes, 'project', v.first));
    setPicks({});
    setPv(undefined);
  });

  // The plan follows the selection (debounced). The first one uses the default selection; items that
  // own destructive steps are then unchecked, so data is never lost unless the user asks for it.
  useEffect(() => {
    if (!cv) return;
    const mine = ++seq.current;
    const t = window.setTimeout(() => {
      core.planBuild(planSelection(cv.changes, selected, picks), options).then((v) => {
        if (mine !== seq.current) return;
        setBuiltFor(inputsKey(selected, picks, options) + again);
        setPv(v);
        setError(undefined);
        if (!settled.current) {
          settled.current = true;
          const bad = new Set(destructiveItems(v.plan));
          if (bad.size) setSelected((s) => new Set([...s].filter((x) => !bad.has(x))));
        }
      }, (e) => { if (mine === seq.current) setError(errorText(e)); });
    }, settled.current ? 250 : 0);
    return () => window.clearTimeout(t);
  }, [cv, selected, picks, options, again, setError]);

  const toggle = (k: string, on: boolean) => setSelected((s) => { const n = new Set(s); if (on) n.add(k); else n.delete(k); return n; });
  const danger = pv ? destructiveSteps(pv.plan) : [];
  const dkey = danger.map((s) => s.sql).join('\n');
  const list = cv ? items(cv.changes, 'project') : [];
  const clashes = cv ? conflictsOf(cv.changes) : [];
  const notes = (item: string) => pv?.plan.steps.filter((s) => s.item === item && s.note && !s.destructive && !pv.plan.checks.some((c) => c.step === s.sql)).map((s) => s.note!) ?? [];
  const tables = pv && cv ? tableNotes(pv.plan, cv.changes) : [];
  const blocked = !!pv && blocking(pv.plan).length > 0;
  const building = builtFor !== inputsKey(selected, picks, options) + again;
  // The first plan unchecks the destructive items: a click in that moment would do the opposite of
  // what the box shows. When it fails the selection is free, to leave out what makes it fail.
  const settling = !pv && !error;
  const ok = !!cv && !!pv && !busy && !building && canRun({ steps: pv.plan.steps.length, readOnly: cv.read_only, protected: cv.protected, typed, database: cv.database, destructive: danger.length > 0, confirmed: confirmedFor === dkey, blocked });

  const notesOf = (t: (typeof tables)[number]) => <PlanNotes key={t.item} notes={t} plan={pv!.plan} changes={cv!.changes} dialect={dialect.label} onRows={setReading} onAgain={() => setAgain((n) => n + 1)} />;
  const grouped = new Set(groups(list, 'project').map((g) => g.key));

  const take = async (itemId: string) => {
    setBusy(true);
    try {
      onImported(await core.syncImport({ import: [itemId], keep_project: [], split: [] }, []));
      await reload();
    } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  };
  const run = async () => {
    setBusy(true);
    setRefused(undefined);
    try { setResult(await core.applyRun(pv!.token, cv!.protected ? typed : null, danger.length > 0 && confirmedFor === dkey)); } catch (e) { setRefused(errorText(e)); setAgain((n) => n + 1); } finally { setBusy(false); }
  };
  const save = async (name: string, text: string) => {
    try { const p = await core.saveText(name, text); if (p) onNotice(tr('Salvato in {0}', 'Saved to {0}', p)); } catch (e) { setError(errorText(e)); }
  };

  if (reading) return <TableRowsDialog id={id} schema={reading.table.schema} name={reading.table.name} where={reading.filter} onClose={() => setReading(undefined)} />;

  if (result && cv) {
    const o = result.outcome;
    // With no choice about the transaction everything is done or nothing is: what counts is each table.
    const whole = !dialect.capabilities.apply.single_transaction;
    return (
      <Dialog width={780} title={o.ok ? tr('Script applicato a {0}', 'Script applied to {0}', cv.database) : tr('Esecuzione non riuscita su {0}', 'Run failed on {0}', cv.database)} sub={whole && o.ok ? tr('Completato in {0}', 'Completed in {0}', duration(o.ms)) : whole && undone(o) ? tr('Tutto è stato annullato: il database è com’era prima.', 'Everything was undone: the database is as it was before.') : outcomeSummary(o, options.single_transaction)} onClose={onClose}
        footer={<><button className="btn" onClick={() => void save(`${cv.database}.log`, result.log)}>{tr('Scarica log', 'Download log')}</button><span className="spacer" /><button className="btn primary" onClick={onClose}>{tr('Chiudi', 'Close')}</button></>}>
        {o.warning && <div className="banner" role="alert"><AlertTriangle size={14} />{o.warning}</div>}
        {o.backup && <div className="banner" role="status">{tr('Backup: {0}', 'Backup: {0}', o.backup)}</div>}
        <div className="dlg-body" style={{ padding: 0 }}>
          {whole && outcomeRows(o, pv!.plan, cv.changes).map((r) => (
            <div key={r.name} className="out-row" data-status={r.status}>
              <div className="sync-row">
                <span className={`tag ${r.status === 'Ok' ? 'added' : r.status === 'Failed' ? 'removed' : 'yellow'}`}>{STATUS_LABEL()[r.status]}</span>
                <span className="mono">{r.name}</span>
                {r.rebuilt && <span className="tag yellow">{tr('ricostruita', 'rebuilt')}</span>}
                <span className="meta mono">{r.changes > 0 && tr('modifiche: {0} · ', 'changes: {0} · ', r.changes)}{r.rows !== null && tr('{0} righe · ', '{0} rows · ', count(r.rows))}{duration(r.ms)}</span>
              </div>
              {r.errors.map((e) => <div key={e} className="field-err" role="alert">{e}</div>)}
            </div>
          ))}
          {!whole && o.steps.map((s, i) => (
            <div key={i} className="out-row" data-status={s.status}>
              <div className="sync-row">
                <span className={`tag ${s.status === 'Ok' ? 'added' : s.status === 'Failed' ? 'removed' : 'yellow'}`}>{STATUS_LABEL()[s.status]}</span>
                <span className="mono" style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{s.sql.split('\n')[0]}</span>
                <span className="meta mono">{phaseLabel(o, s) && `${phaseLabel(o, s)} · `}{s.rows !== null && tr('{0} righe · ', '{0} rows · ', count(s.rows))}{duration(s.ms)}</span>
              </div>
              {s.notices.map((n) => <div key={n} className="muted mono">{n}</div>)}
              {s.error && <div className="field-err" role="alert">{s.error}</div>}
            </div>
          ))}
          {o.verifications.length > 0 && (
            <section aria-label={tr('Verifiche', 'Verifications')}>
              <div className="group-h" style={{ padding: '0 20px' }}>{tr('Verifiche', 'Verifications')}</div>
              {o.verifications.map((v) => (
                <div key={v.what} className="out-row" data-status={v.status}>
                  <div className="sync-row">
                    <span className={`tag ${v.status === 'Ok' ? 'added' : v.status === 'Failed' ? 'removed' : 'yellow'}`}>{v.status === 'Ok' ? tr('Superata', 'Passed') : STATUS_LABEL()[v.status]}</span>
                    <span>{v.what}</span>
                    <span className="meta mono">{duration(v.ms)}</span>
                  </div>
                  {v.error && <div className="field-err" role="alert">{v.error}</div>}
                </div>
              ))}
            </section>
          )}
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog width={1120} title={tr('Applica al database', 'Apply to the database')} onClose={onClose}
      sub={cv && <>{cv.name} · <span className="mono">{cv.database}</span> {cv.env && <span className={`env ${cv.protected ? 'prod' : 'dev'}`}>{cv.env}</span>}
        <Steps labels={[tr('Direzione', 'Direction'), tr('Scegli le modifiche', 'Choose the changes'), tr('Esegui', 'Run')]} current={1} route={<>{tr('Progetto → ', 'Project → ')}{cv.database}</>} /></>}
      footer={<>
        {cv?.protected && <label className="row" style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12 }}>
          <span>{tr('Ambiente protetto. Digita ', 'Protected environment. Type ')}<b className="mono">{cv.database}</b>{tr(' per confermare', ' to confirm')}</span>
          <input className="input mono" style={{ width: 160 }} aria-label={tr('Digita {0} per confermare', 'Type {0} to confirm', cv.database)} value={typed} onChange={(e) => setTyped(e.target.value)} />
        </label>}
        {cv?.path && <span className="faint mono" style={{ fontSize: 11, minWidth: 0, overflowWrap: 'anywhere' }}>{cv.path}</span>}
        <span className="spacer" />
        {blocked && <span className="field-err" role="status">{tr('Ci sono righe da correggere', 'There are rows to correct')}</span>}
        <button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className="btn primary danger" disabled={!ok} onClick={run}>{tr('Esegui', 'Run')}</button>
      </>}>
      {!cv && !error && <div className="dlg-body muted" role="status">{tr('Leggo il database…', 'Reading the database…')}</div>}
      {error && <div className="banner red" role="alert">{error}</div>}
      {refused && <div className="banner red" role="alert">{refused}</div>}
      {cv?.read_only && <div className="banner red" role="status"><AlertTriangle size={14} />{tr('Datasource in sola lettura: l’esecuzione è disabilitata. Puoi comunque copiare o esportare lo script.', 'Read-only datasource: running is disabled. You can still copy or export the script.')}</div>}
      {cv?.protected && cv.uncommitted.length > 0 && <div className="banner" role="status"><AlertTriangle size={14} />{tr('File del Progetto con modifiche non committate: ', 'Project files with uncommitted changes: ')}{cv.uncommitted.join(', ')}.</div>}
      {cv?.warnings.map((w) => <div key={w} className="banner" role="status"><AlertTriangle size={14} />{w}</div>)}
      {danger.length > 0 && (
        <div className="banner-red" role="alert">
          <AlertTriangle size={16} style={{ flex: 'none', color: 'var(--red)' }} />
          <div>
            <b>{danger.length} {danger.length === 1 ? tr('operazione distruttiva', 'destructive operation') : tr('operazioni distruttive', 'destructive operations')}</b>
            {danger.map((s) => <div key={s.sql}><span className="mono">{pv!.plan.rebuilds.find((r) => r.item === s.item)?.table ?? s.sql.split('\n')[0]}</span>{s.note && <span className="muted"> · {s.note}</span>}</div>)}
            <label className="row" style={{ display: 'flex', gap: 8, alignItems: 'center', marginTop: 6 }}>
              <input type="checkbox" className="check" checked={confirmedFor === dkey} onChange={(e) => setConfirmedFor(e.target.checked ? dkey : '')} />{tr('Confermo le operazioni distruttive', 'I confirm the destructive operations')}
            </label>
          </div>
        </div>
      )}
      {cv && (
        <div className="apply-grid">
          <div>
            {!list.length && !clashes.length && <div className="muted" style={{ padding: '8px 0' }}>{tr('Niente da applicare: il database coincide col Progetto.', 'Nothing to apply: the database matches the Project.')}</div>}
            {bySchema(list).map((sc) => {
              const ids = sc.changes.filter((c) => !c.blocked).map((c) => c.id);
              const picked = ids.filter((i) => selected.has(i)).length;
              return (
                <SchemaSection key={sc.schema} plain={!dialect.capabilities.schemas} schema={sc.schema} total={ids.length} picked={picked} disabled={settling}
                  onAll={(on) => setSelected((cur) => { const n = new Set(cur); for (const i of ids) { if (on) n.add(i); else n.delete(i); } return n; })}>
                  {groups(sc.changes, 'project').map((g) => (
                    <section key={g.key} aria-label={g.title}>
                      <div className="group-h">{g.title}</div>
                      {tables.filter((t) => g.key === t.item).map(notesOf)}
                      {g.changes.map((c) => (
                        <ChangeRow key={c.id} c={c} s="project" full={!g.key.startsWith('table:')} checked={selected.has(c.id) && !c.blocked} disabled={!!c.blocked || settling} reason={c.blocked} onCheck={(on) => toggle(c.id, on)}>
                          {notes(c.id).map((n) => <span key={n} className="muted">{n}</span>)}
                        </ChangeRow>
                      ))}
                    </section>
                  ))}
                </SchemaSection>
              );
            })}
            {clashes.length > 0 && (
              <section aria-label={tr('Conflitti', 'Conflicts')}>
                <div className="group-h">{tr('Conflitti', 'Conflicts')}</div>
                {clashes.map((c) => (
                  <div key={c.id} className="item">
                    <ChangeRow c={c} s="project" reason={c.blocked} />
                    <div className="seg" role="group" aria-label={tr('Scelta per {0}', 'Choice for {0}', label(c))} style={{ margin: '0 0 8px 28px', width: 'fit-content' }}>
                      <button disabled={busy} onClick={() => void take(c.id)}>{tr('Prendi il DB', 'Take the DB')}</button>
                      {([['project', tr('Tieni il Progetto', 'Keep the Project')], ['skip', tr('Ignora per ora', 'Ignore for now')]] as const).map(([p, text]) => {
                        const on = (picks[c.id] ?? 'skip') === p;
                        return <button key={p} className={on ? 'on' : ''} aria-pressed={on} disabled={!!c.blocked && p === 'project'} onClick={() => setPicks({ ...picks, [c.id]: p })}>{text}</button>;
                      })}
                    </div>
                  </div>
                ))}
              </section>
            )}
            {tables.filter((t) => !grouped.has(t.item)).map((t) => (
              <section key={t.item} aria-label={itemLabel(t.item, [])}>
                <div className="group-h">{itemLabel(t.item, [])}</div>
                {notesOf(t)}
              </section>
            ))}
            {pv && pv.plan.excluded.length > 0 && (
              <section aria-label={tr('Escluse dal piano', 'Left out of the plan')}>
                <div className="group-h">{tr('Escluse dal piano', 'Left out of the plan')}</div>
                {pv.plan.excluded.map(([item, why]) => <div key={item} className="sync-row"><span className="mono">{dialect.capabilities.schemas ? item : itemLabel(item, cv.changes)}</span><span className="muted">{why}</span></div>)}
              </section>
            )}
          </div>
          <div>
            <div className="sync-row" style={{ marginBottom: 6 }}>
              <span className="group-h" style={{ margin: 0 }}>{tr('Script DDL · {0} {1}', 'DDL script · {0} {1}', dialect.label, cv.version)}</span>
              <span className="spacer" />
              <button className="btn sm" disabled={!pv} onClick={() => navigator.clipboard.writeText(pv!.script).then(() => setCopied(true), () => setError(tr('Copia non riuscita', 'Copy failed')))}><Copy size={13} />{copied ? tr('Copiato', 'Copied') : tr('Copia SQL', 'Copy SQL')}</button>
              <button className="btn sm" disabled={!pv} onClick={() => void save(`${cv.database}.sql`, pv!.script)}>{tr('Esporta .sql', 'Export .sql')}</button>
            </div>
            <div className="code" role="region" aria-label={tr('Script DDL', 'DDL script')} tabIndex={0}>
              {pv ? scriptLines(pv.script).map((l) => <div key={l.n} className={`ln${l.mark ? ` ${l.mark}` : ''}`}><span className="no">{l.n}</span><Sql text={l.text} /></div>) : <span className="faint" style={{ padding: '0 14px' }}>…</span>}
            </div>
          </div>
        </div>
      )}
      {cv?.path && pv && (pv.plan.rebuilds.length > 0 || danger.length > 0) && (
        <div style={{ padding: '10px 20px' }}>
          <label style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
            <input type="checkbox" className="check" checked={options.backup} onChange={(e) => setOptions({ ...options, backup: e.target.checked })} />{tr('Backup del database prima di iniziare', 'Back up the database first')}
          </label>
          <div className={options.backup ? 'faint mono' : 'muted'} style={{ marginLeft: 23, fontSize: 11, overflowWrap: 'anywhere' }}>
            {options.backup ? <>{backupPath(cv.path)}{typeof cv.size === 'number' && ` · ${size(cv.size)}`}</> : tr('Nessun backup: dopo l’esecuzione non si può tornare indietro.', 'No backup: after the run there is no way back.')}
          </div>
        </div>
      )}
      {cv && choices.length > 0 && (
        <div className="sync-row" style={{ padding: '10px 20px' }} role="group" aria-label={tr('Opzioni', 'Options')}>
          {choices.map(([k, text]) => (
            <label key={k} className="row" style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}>
              <input type="checkbox" className="check" checked={options[k]} onChange={(e) => setOptions({ ...options, [k]: e.target.checked })} />{text}
            </label>
          ))}
        </div>
      )}
    </Dialog>
  );
}
