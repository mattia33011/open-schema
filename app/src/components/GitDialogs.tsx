import { useEffect, useState } from 'react';
import type { CommitDraft, GitInfo, RefInfo, ReviewItem, Side } from '../api/bindings';
import { core, errorText } from '../api/core';
import { ReviewFeed } from './ReviewFeed';
import { Dialog } from './ui';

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
    onNotice('Commit inviato'); onClose();
  };
  const commit = (andPush: boolean) => step(async () => {
    if (info.changed.length) { const id = await core.gitCommit(message); onNotice(`Commit ${id}`); }
    if (andPush) await push(); else onClose();
  });
  // Rejected push: bring in what the remote has (the tree is clean now), then try again.
  const pullAndRetry = () => step(async () => {
    const o = await core.gitPull(false);
    if (o.kind === 'Conflicts') { onClose(); onConflicts(); return; }
    if (o.kind === 'Dirty') throw new Error('Ci sono modifiche non committate: committa e riprova');
    setRejected(false);
    await push();
  });
  const trailer = draft?.assisted_by.length ? `AI-Assisted: ${draft.assisted_by.join(', ')}` : undefined;
  return (
    <Dialog width={560} title="Commit" sub={info.branch ? `Ramo ${info.branch}` : undefined} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>Annulla</button>
        <button className="btn" disabled={busy || !message.trim()} onClick={() => void commit(false)}>Commit</button>
        <button className="btn primary" disabled={busy || !canPush || (!message.trim() && info.changed.length > 0)} title={canPush ? undefined : 'Nessun remoto: usa Git ▸ Inizializza'} onClick={() => void commit(true)}>Commit e push</button></>}>
      <div style={{ display: 'grid', gap: 10, padding: '16px 20px' }}>
        {reviewCount > 0 && <div className="field-err" role="alert" style={{ color: 'var(--yellow)' }}>Ci sono {reviewCount} modifiche da revisionare: i marchi <span className="mono">@ai</span> finiranno nel commit.</div>}
        <label style={{ display: 'grid', gap: 6 }}>
          <span className="muted" style={{ fontSize: 12 }}>Messaggio (in inglese, generato dal diff del modello)</span>
          <textarea className="input mono" aria-label="Messaggio del commit" rows={9} value={message} onChange={(e) => setMessage(e.target.value)} />
        </label>
        {trailer && <div className="mono faint" aria-label="Trailer" style={{ fontSize: 12 }}>{trailer}</div>}
        {rejected && <div role="alert" className="field-err">Il remoto ha commit che non hai: <button className="btn sm" disabled={busy} onClick={() => void pullAndRetry()}>Pull e riprova il push</button></div>}
        {error && <div role="alert" className="field-err">{error}</div>}
      </div>
    </Dialog>
  );
}

const CODES: Record<string, string> = { UU: 'modificato da entrambi', AA: 'aggiunto da entrambi', DU: 'eliminato da te, modificato da loro', UD: 'modificato da te, eliminato da loro', AU: 'aggiunto da te', UA: 'aggiunto da loro', DD: 'eliminato da entrambi' };

export function ConflictsDialog({ info, busy, onClose, onAbort, onResolve, onTool, onFinish }: {
  info: GitInfo; busy: boolean; onClose: () => void; onAbort: () => void; onResolve: (path: string, side: Side) => void; onTool: (path: string) => void; onFinish: () => void;
}) {
  const done = info.conflicts.length === 0;
  return (
    <Dialog width={640} title="Conflitti" sub="Per ogni file scegli la tua versione, la loro, o apri lo strumento di merge di Git." onClose={onClose}
      footer={<>
        {info.merging && <button className="btn danger" disabled={busy} onClick={onAbort}>Annulla unione…</button>}
        <span className="spacer" /><button className="btn" onClick={onClose}>Chiudi</button>
        {info.merging && <button className="btn primary" disabled={busy || !done} onClick={onFinish}>Concludi unione</button>}</>}>
      <ul style={{ listStyle: 'none', margin: 0, padding: '8px 20px 16px', display: 'grid', gap: 8 }}>
        {done && <li className="faint">Nessun file in conflitto.</li>}
        {info.conflicts.map((c) => (
          <li key={c.path} style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
            <div style={{ flex: 1, minWidth: 0 }}><div className="mono" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{c.path}</div><div className="faint" style={{ fontSize: 11.5 }}>{CODES[c.code] ?? c.code}</div></div>
            <button className="btn sm" disabled={busy} aria-label={`Mia ${c.path}`} onClick={() => onResolve(c.path, 'Mine')}>Mia</button>
            <button className="btn sm" disabled={busy} aria-label={`Loro ${c.path}`} onClick={() => onResolve(c.path, 'Theirs')}>Loro</button>
            {['UU', 'AA'].includes(c.code) && <button className="btn sm" disabled={busy} aria-label={`Strumento ${c.path}`} onClick={() => onTool(c.path)}>Strumento esterno</button>}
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
    <Dialog width={720} title="Confronta con…" sub="Differenze del modello tra il Progetto aperto e un commit o un ramo." onClose={onClose}>
      <div style={{ display: 'grid', gap: 10, padding: '16px 20px' }}>
        <select className="input" aria-label="Commit o ramo" value={rev} onChange={(e) => void pick(e.target.value)}>
          <option value="">Scegli…</option>
          {refs.map((r) => <option key={`${r.kind}:${r.name}`} value={r.name}>{r.kind === 'commit' ? `${r.name} · ${r.detail}` : `${r.kind === 'remote' ? 'remoto' : 'ramo'} ${r.name}`}</option>)}
        </select>
        {error && <div role="alert" className="field-err">{error}</div>}
        {items && (items.length ? <div style={{ maxHeight: 420, overflow: 'auto' }}><ReviewFeed items={items} title={`Differenze con ${rev}`} /></div> : <p className="faint">Nessuna differenza nel modello.</p>)}
      </div>
    </Dialog>
  );
}

export function UrlDialog({ title, label, confirmLabel, optional, onConfirm, onClose }: {
  title: string; label: string; confirmLabel: string; optional?: boolean; onConfirm: (url: string) => void; onClose: () => void;
}) {
  const [v, setV] = useState('');
  const ok = optional || v.trim().length > 0;
  return (
    <Dialog width={460} title={title} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>Annulla</button><button className="btn primary" disabled={!ok} onClick={() => onConfirm(v.trim())}>{confirmLabel}</button></>}>
      <label style={{ display: 'grid', gap: 6, padding: '16px 20px' }}>
        <span className="muted" style={{ fontSize: 12 }}>{label}</span>
        <input className="input" autoFocus value={v} onChange={(e) => setV(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter' && ok) onConfirm(v.trim()); }} />
        <span className="faint" style={{ fontSize: 11.5 }}>Usa il Git del sistema: le credenziali sono quelle già configurate lì.</span>
      </label>
    </Dialog>
  );
}
