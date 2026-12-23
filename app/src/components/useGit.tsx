import { useCallback, useEffect, useRef, useState, type ReactNode } from 'react';
import { ArrowDownToLine, GitBranch } from 'lucide-react';
import type { GitInfo, PullOutcome } from '../api/bindings';
import { core, errorText, pickFolder } from '../api/core';
import { CommitDialog, CompareDialog, ConflictsDialog, UrlDialog } from './GitDialogs';
import { gitMenuItems, gitNotice } from '../lib/git';
import { ConfirmDialog, Dialog, Menu } from './ui';

type Dlg = 'commit' | 'dirty' | 'conflicts' | 'compare' | 'init' | 'clone' | 'abort' | null;

/** Everything Git in the window: the menu for the top bar, the banner, and the dialogs. */
export function useGit({ root, reviewCount, onError, onNotice, onOpen }: {
  root?: string; reviewCount: number; onError: (m: string | undefined) => void; onNotice: (m: string) => void; onOpen: (path: string) => void;
}) {
  const [info, setInfo] = useState<GitInfo>();
  const [dlg, setDlg] = useState<Dlg>(null);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  useEffect(() => { busyRef.current = busy; }, [busy]);
  const refresh = useCallback(async () => {
    try { setInfo(await core.gitInfo()); } catch { setInfo(undefined); }
  }, []);

  // On open: what Git says, then a fetch in the background so the banner can offer a Pull.
  useEffect(() => {
    if (!root) return;
    let live = true;
    void (async () => {
      await refresh();
      const i = await core.gitInfo().catch(() => undefined);
      if (live && i?.configured && i.upstream) { await core.gitFetch().catch(() => {}); if (live) await refresh(); }
    })();
    return () => { live = false; };
  }, [root, refresh]);
  useEffect(() => {
    if (!root) return;
    // Not while a git command runs: its own refresh follows.
    const on = () => { if (!busyRef.current) void refresh(); };
    window.addEventListener('focus', on);
    return () => window.removeEventListener('focus', on);
  }, [root, refresh]);

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    try { await f(); onError(undefined); } catch (e) { onError(errorText(e)); } finally { setBusy(false); await refresh(); }
  };
  const settle = (o: PullOutcome) => {
    if (o.kind === 'Dirty') setDlg('dirty');
    else if (o.kind === 'Conflicts') setDlg('conflicts');
    else { setDlg(null); onNotice(gitNotice(o)); }
  };
  const pull = (stash: boolean) => run(async () => settle(await core.gitPull(stash)));

  const menu: ReactNode = info && (
    <Menu align="right" label="Git" trigger={(open) => (
      <button className="btn" aria-haspopup="menu" onClick={open} title={info.configured ? `Ramo ${info.branch ?? '—'}` : 'Git non è configurato'}>
        <GitBranch size={14} />{info.configured ? (info.branch ?? 'Git') : 'Git'}
      </button>
    )} items={gitMenuItems(info, { commit: () => setDlg('commit'), pull: () => void pull(false), compare: () => setDlg('compare'), init: () => setDlg('init'), apply: () => void run(async () => settle(await core.gitStashApply())), conflicts: () => setDlg('conflicts') })} />
  );

  const banner = info?.configured && (info.merging || info.conflicts.length > 0 || info.behind > 0 || info.stash) && (
    <div className="gitbar" role="status" aria-label="Git">
      <ArrowDownToLine size={14} />
      {info.merging || info.conflicts.length > 0
        ? <><span>{info.merging ? 'Unione in corso: ' : 'Conflitti da risolvere: '}{info.conflicts.length} file in conflitto.</span><button className="btn sm" onClick={() => setDlg('conflicts')}>Risolvi…</button></>
        : info.behind > 0
          ? <><span>Ci sono {info.behind} commit nuovi su {info.upstream}.</span><button className="btn sm primary" disabled={busy} onClick={() => void pull(false)}>Pull</button></>
          : <><span>Hai modifiche messe da parte da un Pull.</span><button className="btn sm" disabled={busy} onClick={() => void run(async () => settle(await core.gitStashApply()))}>Riapplica</button></>}
    </div>
  );

  const close = () => setDlg(null);
  const dialogs = (
    <>
      {dlg === 'clone' && <UrlDialog title="Clona da Git" label="URL del repository" confirmLabel="Scegli la cartella…" probe={core.gitProbe} onClose={close}
        onConfirm={(url) => void run(async () => {
          const into = await pickFolder('Cartella di destinazione (vuota)');
          if (!into) return;
          await core.gitClone(url, into);
          close();
          onOpen(into);
        })} />}
      {info && <>
      {dlg === 'commit' && <CommitDialog info={info} reviewCount={reviewCount} onClose={close} onNotice={onNotice} onConflicts={() => setDlg('conflicts')} refresh={refresh} />}
      {dlg === 'dirty' && (
        <Dialog width={480} title="Hai modifiche non committate" onClose={close}
          footer={<><span className="spacer" /><button className="btn" onClick={close}>Annulla</button>
            <button className="btn" onClick={() => setDlg('commit')}>Committa…</button>
            <button className="btn primary" disabled={busy} onClick={() => void pull(true)}>Metti da parte e riapplica</button></>}>
          <div className="muted" style={{ padding: '16px 20px', lineHeight: 1.6 }}>
            Il Pull non sovrascrive niente in silenzio. Committa le modifiche, oppure mettile da parte (stash): vengono riapplicate dopo il Pull.
            <ul className="mono" style={{ fontSize: 12 }}>{info.changed.slice(0, 8).map((f) => <li key={f}>{f}</li>)}{info.changed.length > 8 && <li>… e altri {info.changed.length - 8}</li>}</ul>
          </div>
        </Dialog>
      )}
      {dlg === 'conflicts' && <ConflictsDialog info={info} busy={busy} onClose={close} onAbort={() => setDlg('abort')}
        onResolve={(path, side) => void run(async () => core.gitResolve(path, side))} onTool={(path) => void run(async () => core.gitResolveTool(path))}
        onFinish={() => void run(async () => { await core.gitFinishMerge(); close(); onNotice('Unione conclusa'); })} />}
      {dlg === 'abort' && <ConfirmDialog title="Annullare l'unione?" danger confirmLabel="Annulla unione" onClose={() => setDlg('conflicts')}
        body="Si torna a com'era prima del Pull. Le scelte fatte sui file in conflitto vanno perse." onConfirm={() => void run(async () => { await core.gitAbortMerge(); setDlg(null); })} />}
      {dlg === 'compare' && <CompareDialog onClose={close} />}
      {dlg === 'init' && <UrlDialog title="Inizializza Git" label="URL del remoto (facoltativo)" optional confirmLabel="Inizializza"
        onClose={close} onConfirm={(url) => void run(async () => { await core.gitInit(url || null); close(); onNotice('Git inizializzato'); })} />}
      </>}
    </>
  );
  return { info: root ? info : undefined, menu, banner, dialogs, openClone: () => setDlg('clone') };
}

