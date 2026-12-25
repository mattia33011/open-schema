import { useEffect, useState } from 'react';
import { AlertTriangle, Check } from 'lucide-react';
import type { CommitDraft, GitInfo, RefInfo, ReviewItem, Side } from '../api/bindings';
import { core, errorText, type RemoteScan } from '../api/core';
import { ReviewFeed } from './ReviewFeed';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

export function CommitDialog({ info, reviewCount, onClose, onNotice, onConflicts, refresh }: {
  info: GitInfo; reviewCount: number; onClose: () => void; onNotice: (m: string) => void; onConflicts: () => void; refresh: () => Promise<void>;
}) {
  const [draft, setDraft] = useState<CommitDraft>();
  const [message, setMessage] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [rejected, setRejected] = useState(false);
  useEffect(() => {
    void core.gitDraft().then((d) => { setDraft(d); setMessage(d.message); }, (e) => setError(errorText(e)));
  }, []);
  const canPush = info.upstream !== null || info.remotes.length > 0;
  const step = async (f: () => Promise<void>) => {
    setBusy(true); setError(undefined);
    try { await f(); } catch (e) { setError(errorText(e)); } finally { setBusy(false); await refresh(); }
  };
  const push = async () => {
    const r = await core.gitPush();
    if (r.kind === 'Rejected') { setRejected(true); return; }
    onNotice(tr('Commit inviato', 'Commit pushed')); onClose();
  };
  const commit = (andPush: boolean) => step(async () => {
    if (info.changed.length) { const id = await core.gitCommit(message); onNotice(`Commit ${id}`); }
    if (andPush) await push(); else onClose();
  });
  // Rejected push: bring in what the remote has (the tree is clean now), then try again.
  const pullAndRetry = () => step(async () => {
    const o = await core.gitPull(false);
    if (o.kind === 'Conflicts') { onClose(); onConflicts(); return; }
    if (o.kind === 'Dirty') throw new Error(tr('Ci sono modifiche non committate: committa e riprova', 'There are uncommitted changes: commit and try again'));
    setRejected(false);
    await push();
  });
  const trailer = draft?.assisted_by.length ? `AI-Assisted: ${draft.assisted_by.join(', ')}` : undefined;
  return (
    <Dialog width={560} title="Commit" sub={info.branch ? tr(`Ramo ${info.branch}`, `Branch ${info.branch}`) : undefined} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className="btn" disabled={busy || !message.trim()} onClick={() => void commit(false)}>Commit</button>
        <button className="btn primary" disabled={busy || !canPush || (!message.trim() && info.changed.length > 0)} title={canPush ? undefined : tr('Nessun remoto: usa Git ▸ Inizializza', 'No remote: use Git ▸ Initialize')} onClick={() => void commit(true)}>{tr('Commit e push', 'Commit and push')}</button></>}>
      <div style={{ display: 'grid', gap: 10, padding: '16px 20px' }}>
        {reviewCount > 0 && <div className="field-err" role="alert" style={{ color: 'var(--yellow)' }}>{tr('Ci sono ', 'There are ')}{reviewCount}{tr(' modifiche da revisionare: i marchi ', ' changes to review: the ')}<span className="mono">@ai</span>{tr(' finiranno nel commit.', ' marks will end up in the commit.')}</div>}
        <label style={{ display: 'grid', gap: 6 }}>
          <span className="muted" style={{ fontSize: 12 }}>{tr('Messaggio (in inglese, generato dal diff del modello)', 'Message (generated from the model diff)')}</span>
          <textarea className="input mono" aria-label={tr('Messaggio del commit', 'Commit message')} rows={9} value={message} onChange={(e) => setMessage(e.target.value)} />
        </label>
        {trailer && <div className="mono faint" aria-label="Trailer" style={{ fontSize: 12 }}>{trailer}</div>}
        {rejected && <div role="alert" className="field-err">{tr('Il remoto ha commit che non hai: ', 'The remote has commits you don\'t have: ')}<button className="btn sm" disabled={busy} onClick={() => void pullAndRetry()}>{tr('Pull e riprova il push', 'Pull and retry the push')}</button></div>}
        {error && <div role="alert" className="field-err">{error}</div>}
      </div>
    </Dialog>
  );
}

const CODES = (): Record<string, string> => ({ UU: tr('modificato da entrambi', 'changed by both'), AA: tr('aggiunto da entrambi', 'added by both'), DU: tr('eliminato da te, modificato da loro', 'deleted by you, changed by them'), UD: tr('modificato da te, eliminato da loro', 'changed by you, deleted by them'), AU: tr('aggiunto da te', 'added by you'), UA: tr('aggiunto da loro', 'added by them'), DD: tr('eliminato da entrambi', 'deleted by both') });

export function ConflictsDialog({ info, busy, onClose, onAbort, onResolve, onTool, onFinish }: {
  info: GitInfo; busy: boolean; onClose: () => void; onAbort: () => void; onResolve: (path: string, side: Side) => void; onTool: (path: string) => void; onFinish: () => void;
}) {
  const done = info.conflicts.length === 0;
  const [opened] = useState(info.conflicts.length); // how many there were when the dialog opened
  const total = Math.max(opened, info.conflicts.length);
  const solved = total - info.conflicts.length;
  return (
    <Dialog width={640} title={tr('Conflitti', 'Conflicts')} onClose={onClose}
      sub={<>{tr('Per ogni file scegli la tua versione, la loro, o apri lo strumento di merge di Git.', 'For each file choose your version, theirs, or open Git\'s merge tool.')}
        {total > 0 && <div className="progress-line"><div className="bar"><span style={{ width: `${(solved / total) * 100}%` }} /></div><span>{solved}{tr(' di ', ' of ')}{total}{tr(' risolti', ' resolved')}</span></div>}</>}
      footer={<>
        {info.merging && <button className="btn danger" disabled={busy} onClick={onAbort}>{tr('Annulla unione…', 'Abort merge…')}</button>}
        <span className="spacer" /><button className="btn" onClick={onClose}>{tr('Chiudi', 'Close')}</button>
        {info.merging && <button className="btn primary" disabled={busy || !done} onClick={onFinish}>{tr('Concludi unione', 'Finish merge')}</button>}</>}>
      <ul style={{ listStyle: 'none', margin: 0, padding: '8px 20px 16px', display: 'grid', gap: 8 }}>
        {done && <li className="faint">{tr('Nessun file in conflitto.', 'No files in conflict.')}</li>}
        {info.conflicts.map((c) => (
          <li key={c.path} style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
            <div style={{ flex: 1, minWidth: 0 }}><div className="mono" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{c.path}</div><div className="faint" style={{ fontSize: 11.5 }}>{CODES()[c.code] ?? c.code}</div></div>
            <button className="btn sm" disabled={busy} aria-label={tr(`Mia ${c.path}`, `Mine ${c.path}`)} onClick={() => onResolve(c.path, 'Mine')}>{tr('Mia', 'Mine')}</button>
            <button className="btn sm" disabled={busy} aria-label={tr(`Loro ${c.path}`, `Theirs ${c.path}`)} onClick={() => onResolve(c.path, 'Theirs')}>{tr('Loro', 'Theirs')}</button>
            {['UU', 'AA'].includes(c.code) && <button className="btn sm" disabled={busy} aria-label={tr(`Strumento ${c.path}`, `Tool ${c.path}`)} onClick={() => onTool(c.path)}>{tr('Strumento esterno', 'External tool')}</button>}
          </li>
        ))}
      </ul>
    </Dialog>
  );
}

export function CompareDialog({ onClose }: { onClose: () => void }) {
  const [refs, setRefs] = useState<RefInfo[]>([]);
  const [rev, setRev] = useState('');
  const [items, setItems] = useState<ReviewItem[]>();
  const [error, setError] = useState<string>();
  useEffect(() => { void core.gitRefs().then(setRefs, (e) => setError(errorText(e))); }, []);
  const pick = async (r: string) => {
    setRev(r); setItems(undefined); setError(undefined);
    if (!r) return;
    try { setItems(await core.gitDiff(r)); } catch (e) { setError(errorText(e)); }
  };
  return (
    <Dialog width={720} title={tr('Confronta con…', 'Compare with…')} sub={tr('Differenze del modello tra il Progetto aperto e un commit o un ramo.', 'Model differences between the open Project and a commit or a branch.')} onClose={onClose}>
      <div style={{ display: 'grid', gap: 10, padding: '16px 20px' }}>
        <select className="input" aria-label={tr('Commit o ramo', 'Commit or branch')} value={rev} onChange={(e) => void pick(e.target.value)}>
          <option value="">{tr('Scegli…', 'Choose…')}</option>
          {refs.map((r) => <option key={`${r.kind}:${r.name}`} value={r.name}>{r.kind === 'commit' ? `${r.name} · ${r.detail}` : `${r.kind === 'remote' ? tr('remoto', 'remote') : tr('ramo', 'branch')} ${r.name}`}</option>)}
        </select>
        {error && <div role="alert" className="field-err">{error}</div>}
        {items && (items.length ? <div style={{ maxHeight: 420, overflow: 'auto' }}><ReviewFeed items={items} title={tr(`Differenze con ${rev}`, `Differences with ${rev}`)} /></div> : <p className="faint">{tr('Nessuna differenza nel modello.', 'No differences in the model.')}</p>)}
      </div>
    </Dialog>
  );
}

const scanText = (r: RemoteScan): { ok: boolean; text: string } => {
  if (r.project) return { ok: true, text: tr('Contiene open-schema.yaml: si apre come Progetto.', 'It contains open-schema.yaml: it opens as a Project.') };
  if (r.projects.length) return { ok: true, text: tr(`Nessun Progetto nella radice, ma ne contiene ${r.projects.length}: ${r.projects.slice(0, 3).join(', ')}${r.projects.length > 3 ? '…' : ''}.`, `No Project at the root, but it holds ${r.projects.length}: ${r.projects.slice(0, 3).join(', ')}${r.projects.length > 3 ? '…' : ''}.`) };
  if (r.dbs) return { ok: true, text: tr(`Contiene ${r.dbs} ${r.dbs === 1 ? tr('modello', 'model') : tr('modelli', 'models')} DbSchema (.dbs): potrai importarli.`, `It holds ${r.dbs} DbSchema ${r.dbs === 1 ? tr('modello', 'model') : tr('modelli', 'models')} (.dbs): you can import them.`) };
  return { ok: false, text: tr('Non contiene open-schema.yaml né modelli .dbs: si clona lo stesso, ma non si aprirà come Progetto.', 'It contains neither open-schema.yaml nor .dbs models: it can be cloned, but it will not open as a Project.') };
};

export function UrlDialog({ title, label, confirmLabel, optional, probe, onConfirm, onClose }: {
  title: string; label: string; confirmLabel: string; optional?: boolean; /** Checks what the repository holds, on request. */ probe?: (url: string) => Promise<RemoteScan>; onConfirm: (url: string) => void; onClose: () => void;
}) {
  const [v, setV] = useState('');
  const [scan, setScan] = useState<{ busy?: boolean; ok?: boolean; text?: string; error?: string }>({});
  const ok = optional || v.trim().length > 0;
  const check = async () => {
    setScan({ busy: true });
    try { setScan(scanText(await probe!(v.trim()))); } catch (e) { setScan({ error: errorText(e) }); }
  };
  return (
    <Dialog width={probe ? 520 : 460} title={title} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button><button className="btn primary" disabled={!ok} onClick={() => onConfirm(v.trim())}>{confirmLabel}</button></>}>
      <label style={{ display: 'grid', gap: 6, padding: '16px 20px' }}>
        <span className="muted" style={{ fontSize: 12 }}>{label}</span>
        <span style={{ display: 'flex', gap: 8 }}>
          <input className="input" style={{ flex: 1 }} autoFocus value={v} onChange={(e) => { setV(e.target.value); setScan({}); }} onKeyDown={(e) => { if (e.key === 'Enter' && ok) onConfirm(v.trim()); }} />
          {probe && <button type="button" className="btn" disabled={!ok || scan.busy} aria-label={tr('Controlla il repository', 'Check the repository')} onClick={() => void check()}>{scan.busy ? tr('Controllo…', 'Checking…') : tr('Controlla', 'Check')}</button>}
        </span>
        {scan.error && <span role="alert" className="field-err">{scan.error}</span>}
        {scan.text && <span role="status" className={`scan ${scan.ok ? 'ok' : 'warn'}`}>{scan.ok ? <Check size={14} /> : <AlertTriangle size={14} />}{scan.text}</span>}
        <span className="faint" style={{ fontSize: 11.5 }}>{tr('Usa il Git del sistema: le credenziali sono quelle già configurate lì.', 'Uses the system\'s Git: the credentials are the ones already set up there.')}{probe && tr(' Il controllo scarica solo l’elenco dei file.', ' The check only downloads the list of files.')}</span>
      </label>
    </Dialog>
  );
}
