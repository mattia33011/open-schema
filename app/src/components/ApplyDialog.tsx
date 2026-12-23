import { useEffect, useRef, useState } from 'react';
import { AlertTriangle, Copy } from 'lucide-react';
import type { ApplyResult, PlanOptions } from '../api/bindings';
import { core, errorText, type ApplyView, type CompareView, type PlanView } from '../api/core';
import { bySchema, canRun, conflicts as conflictsOf, defaultSelection, destructiveItems, destructiveSteps, duration, groups, inputsKey, items, label, outcomeSummary, planSelection, scriptLines, STATUS_IT, type Pick } from '../lib/datasource';
import { ChangeRow } from './ChangeRow';
import { SchemaSection } from './SchemaSection';
import { useCompare } from './useCompare';
import { Dialog, Sql, Steps } from './ui';

const OPTIONS: [keyof PlanOptions, string][] = [['single_transaction', 'Esegui in un’unica transazione'], ['concurrently', 'CREATE INDEX CONCURRENTLY'], ['not_valid', 'Vincoli NOT VALID + VALIDATE']];

/** Applica (SPEC §5.5, screens 03 and 03b): choose, read the DDL script, confirm, run, see the outcome. */
export function ApplyDialog({ id, schemas, onClose, onImported, onNotice }: { id: string; schemas: string[]; onClose: () => void; onImported: (r: ApplyResult) => void; onNotice: (m: string) => void }) {
  const [selected, setSelected] = useState(new Set<string>());
  const [picks, setPicks] = useState<Record<string, Pick>>({});
  const [options, setOptions] = useState<PlanOptions>({ single_transaction: true, concurrently: false, not_valid: false });
  const [pv, setPv] = useState<PlanView>();
  const [typed, setTyped] = useState('');
  const [confirmedFor, setConfirmedFor] = useState('');
  const [result, setResult] = useState<ApplyView>();
  const [busy, setBusy] = useState(false);
  // Inputs of the plan on screen: while they differ from the current ones a new plan is being
  // built, and Esegui waits, so what runs is always what is shown.
  const [builtFor, setBuiltFor] = useState('');
  const [copied, setCopied] = useState(false);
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
        setBuiltFor(inputsKey(selected, picks, options));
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
  }, [cv, selected, picks, options, setError]);

  const toggle = (k: string, on: boolean) => setSelected((s) => { const n = new Set(s); if (on) n.add(k); else n.delete(k); return n; });
  const danger = pv ? destructiveSteps(pv.plan) : [];
  const dkey = danger.map((s) => s.sql).join('\n');
  const list = cv ? items(cv.changes, 'project') : [];
  const clashes = cv ? conflictsOf(cv.changes) : [];
  const notes = (item: string) => pv?.plan.steps.filter((s) => s.item === item && s.note && !s.destructive).map((s) => s.note!) ?? [];
  const building = builtFor !== inputsKey(selected, picks, options);
  const ok = !!cv && !!pv && !busy && !building && canRun({ steps: pv.plan.steps.length, readOnly: cv.read_only, protected: cv.protected, typed, database: cv.database, destructive: danger.length > 0, confirmed: confirmedFor === dkey });

  const take = async (itemId: string) => {
    setBusy(true);
    try {
      onImported(await core.syncImport({ import: [itemId], keep_project: [], split: [] }, []));
      await reload();
    } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  };
  const run = async () => {
    setBusy(true);
    try { setResult(await core.applyRun(pv!.token, cv!.protected ? typed : null, danger.length > 0 && confirmedFor === dkey)); } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  };
  const save = async (name: string, text: string) => {
    try { const p = await core.saveText(name, text); if (p) onNotice(`Salvato in ${p}`); } catch (e) { setError(errorText(e)); }
  };

  if (result && cv) {
    const o = result.outcome;
    return (
      <Dialog width={780} title={o.ok ? `Script applicato a ${cv.database}` : `Esecuzione non riuscita su ${cv.database}`} sub={outcomeSummary(o, options.single_transaction)} onClose={onClose}
        footer={<><button className="btn" onClick={() => void save(`${cv.database}.log`, result.log)}>Scarica log</button><span className="spacer" /><button className="btn primary" onClick={onClose}>Chiudi</button></>}>
        <div className="dlg-body" style={{ padding: 0 }}>
          {o.steps.map((s, i) => (
            <div key={i} className="out-row" data-status={s.status}>
              <div className="sync-row">
                <span className={`tag ${s.status === 'Ok' ? 'added' : s.status === 'Failed' ? 'removed' : 'yellow'}`}>{STATUS_IT[s.status]}</span>
                <span className="mono" style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{s.sql.split('\n')[0]}</span>
                <span className="meta mono">{s.rows !== null && `${s.rows.toLocaleString('it-IT')} righe · `}{duration(s.ms)}</span>
              </div>
              {s.notices.map((n) => <div key={n} className="muted mono">{n}</div>)}
              {s.error && <div className="field-err" role="alert">{s.error}</div>}
            </div>
          ))}
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog width={1120} title="Applica al database" onClose={onClose}
      sub={cv && <>{cv.name} · <span className="mono">{cv.database}</span> {cv.env && <span className={`env ${cv.protected ? 'prod' : 'dev'}`}>{cv.env}</span>}
        <Steps labels={['Direzione', 'Scegli le modifiche', 'Esegui']} current={1} route={<>Progetto → {cv.database}</>} /></>}
      footer={<>
        {cv?.protected && <label className="row" style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12 }}>
          <span>Ambiente protetto. Digita <b className="mono">{cv.database}</b> per confermare</span>
          <input className="input mono" style={{ width: 160 }} aria-label={`Digita ${cv.database} per confermare`} value={typed} onChange={(e) => setTyped(e.target.value)} />
        </label>}
        <span className="spacer" />
        <button className="btn" onClick={onClose}>Annulla</button>
        <button className="btn primary danger" disabled={!ok} onClick={run}>Esegui</button>
      </>}>
      {!cv && !error && <div className="dlg-body muted" role="status">Leggo il database…</div>}
      {error && <div className="banner red" role="alert">{error}</div>}
      {cv?.read_only && <div className="banner red" role="status"><AlertTriangle size={14} />Datasource in sola lettura: l’esecuzione è disabilitata. Puoi comunque copiare o esportare lo script.</div>}
      {cv?.protected && cv.uncommitted.length > 0 && <div className="banner" role="status"><AlertTriangle size={14} />File del Progetto con modifiche non committate: {cv.uncommitted.join(', ')}.</div>}
      {cv?.warnings.map((w) => <div key={w} className="banner" role="status"><AlertTriangle size={14} />{w}</div>)}
      {danger.length > 0 && (
        <div className="banner-red" role="alert">
          <AlertTriangle size={16} style={{ flex: 'none', color: 'var(--red)' }} />
          <div>
            <b>{danger.length} {danger.length === 1 ? 'operazione distruttiva' : 'operazioni distruttive'}</b>
            {danger.map((s) => <div key={s.sql}><span className="mono">{s.sql.split('\n')[0]}</span>{s.note && <span className="muted"> · {s.note}</span>}</div>)}
            <label className="row" style={{ display: 'flex', gap: 8, alignItems: 'center', marginTop: 6 }}>
              <input type="checkbox" className="check" checked={confirmedFor === dkey} onChange={(e) => setConfirmedFor(e.target.checked ? dkey : '')} />Confermo le operazioni distruttive
            </label>
          </div>
        </div>
      )}
      {cv && (
        <div className="apply-grid">
          <div>
            {!list.length && !clashes.length && <div className="muted" style={{ padding: '8px 0' }}>Niente da applicare: il database coincide col Progetto.</div>}
            {bySchema(list).map((sc) => {
              const ids = sc.changes.filter((c) => !c.blocked).map((c) => c.id);
              const picked = ids.filter((i) => selected.has(i)).length;
              return (
                <SchemaSection key={sc.schema} schema={sc.schema} total={ids.length} picked={picked}
                  onAll={(on) => setSelected((cur) => { const n = new Set(cur); for (const i of ids) { if (on) n.add(i); else n.delete(i); } return n; })}>
                  {groups(sc.changes, 'project').map((g) => (
                    <section key={g.key} aria-label={g.title}>
                      <div className="group-h">{g.title}</div>
                      {g.changes.map((c) => (
                        <ChangeRow key={c.id} c={c} s="project" full={!g.key.startsWith('table:')} checked={selected.has(c.id) && !c.blocked} disabled={!!c.blocked} reason={c.blocked} onCheck={(on) => toggle(c.id, on)}>
                          {notes(c.id).map((n) => <span key={n} className="muted">{n}</span>)}
                        </ChangeRow>
                      ))}
                    </section>
                  ))}
                </SchemaSection>
              );
            })}
            {clashes.length > 0 && (
              <section aria-label="Conflitti">
                <div className="group-h">Conflitti</div>
                {clashes.map((c) => (
                  <div key={c.id} className="item">
                    <ChangeRow c={c} s="project" reason={c.blocked} />
                    <div className="seg" role="group" aria-label={`Scelta per ${label(c)}`} style={{ margin: '0 0 8px 28px', width: 'fit-content' }}>
                      <button disabled={busy} onClick={() => void take(c.id)}>Prendi il DB</button>
                      {([['project', 'Tieni il Progetto'], ['skip', 'Ignora per ora']] as const).map(([p, text]) => {
                        const on = (picks[c.id] ?? 'skip') === p;
                        return <button key={p} className={on ? 'on' : ''} aria-pressed={on} disabled={!!c.blocked && p === 'project'} onClick={() => setPicks({ ...picks, [c.id]: p })}>{text}</button>;
                      })}
                    </div>
                  </div>
                ))}
              </section>
            )}
            {pv && pv.plan.excluded.length > 0 && (
              <section aria-label="Escluse dal piano">
                <div className="group-h">Escluse dal piano</div>
                {pv.plan.excluded.map(([item, why]) => <div key={item} className="sync-row"><span className="mono">{item}</span><span className="muted">{why}</span></div>)}
              </section>
            )}
          </div>
          <div>
            <div className="sync-row" style={{ marginBottom: 6 }}>
              <span className="group-h" style={{ margin: 0 }}>Script DDL · PostgreSQL {cv.version}</span>
              <span className="spacer" />
              <button className="btn sm" disabled={!pv} onClick={() => navigator.clipboard.writeText(pv!.script).then(() => setCopied(true), () => setError('Copia non riuscita'))}><Copy size={13} />{copied ? 'Copiato' : 'Copia SQL'}</button>
              <button className="btn sm" disabled={!pv} onClick={() => void save(`${cv.database}.sql`, pv!.script)}>Esporta .sql</button>
            </div>
            <div className="code" role="region" aria-label="Script DDL" tabIndex={0}>
              {pv ? scriptLines(pv.script).map((l) => <div key={l.n} className={`ln${l.mark ? ` ${l.mark}` : ''}`}><span className="no">{l.n}</span><Sql text={l.text} /></div>) : <span className="faint" style={{ padding: '0 14px' }}>…</span>}
            </div>
          </div>
        </div>
      )}
      {cv && (
        <div className="sync-row" style={{ padding: '10px 20px' }} role="group" aria-label="Opzioni">
          {OPTIONS.map(([k, text]) => (
            <label key={k} className="row" style={{ display: 'flex', gap: 6, alignItems: 'center', fontSize: 12 }}>
              <input type="checkbox" className="check" checked={options[k]} onChange={(e) => setOptions({ ...options, [k]: e.target.checked })} />{text}
            </label>
          ))}
        </div>
      )}
    </Dialog>
  );
}
