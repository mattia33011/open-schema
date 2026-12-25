import { useCallback, useEffect, useRef, useState } from 'react';
import { ArrowUpCircle, X } from 'lucide-react';
import { core, errorText, type UpdateInfo } from '../api/core';
import { progressText } from '../lib/update';
import { Dialog } from './ui';

export const RELEASES = 'https://github.com/mattia33011/open-schema/releases/latest';
type State = { step: 'checking' | 'none' | 'found' } | { step: 'installing'; text: string; share?: number } | { step: 'error'; text: string };

/** The app's version and its updates: a silent check at start, one on request, the installation. */
export function useUpdate({ running }: { /** A terminal or an agent is open: it closes with the restart. */ running: boolean }) {
  const [version, setVersion] = useState('');
  const [found, setFound] = useState<UpdateInfo | null>(null);
  const [told, setTold] = useState(false);
  const [state, setState] = useState<State>();
  const started = useRef(false);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void core.version().then(setVersion, () => {});
    // Offline, or no release yet: nothing to say at start.
    void core.updateCheck().then(setFound, () => {});
  }, []);

  const check = async () => {
    setState({ step: 'checking' });
    try {
      const u = await core.updateCheck();
      setFound(u);
      setState((s) => s && { step: u ? 'found' : 'none' }); // unless closed meanwhile
    } catch (e) { setState((s) => s && { step: 'error', text: errorText(e) }); }
  };
  const open = () => { setTold(true); if (found) setState({ step: 'found' }); else void check(); };
  const install = async () => {
    setState({ step: 'installing', text: 'Scaricamento…' });
    try {
      await core.updateInstall((p) => setState({ step: 'installing', ...progressText(p) }));
    } catch (e) { setState({ step: 'error', text: errorText(e) }); }
  };
  const busy = state?.step === 'installing';
  const close = useCallback(() => { if (!busy) setState(undefined); }, [busy]);

  const badge = version && (
    <button className={`ver${found ? ' new' : ''}`} onClick={open} title={found ? 'Mostra l\'aggiornamento' : 'Controlla aggiornamenti'}>
      {found ? <><ArrowUpCircle size={12} />Aggiorna alla {found.version}</> : `v${version}`}
    </button>
  );
  const ui = (
    <>
      {found && !told && !state && (
        <div className="upd-toast" role="status">
          <ArrowUpCircle size={18} />
          <div><b>È disponibile la versione {found.version}</b><div className="muted">Stai usando la {version}.</div></div>
          <button className="btn sm primary" onClick={open}>Aggiorna…</button>
          <button className="icon-btn sm" aria-label="Più tardi" title="Più tardi" onClick={() => setTold(true)}><X size={14} /></button>
        </div>
      )}
      {state && (
        <Dialog title="Aggiornamenti" width={460} onClose={close} footer={<>
          <span className="spacer" />
          {state.step === 'found' && <><button className="btn" onClick={close}>Più tardi</button><button className="btn primary" onClick={() => void install()}>Aggiorna e riavvia</button></>}
          {state.step === 'error' && <><button className="btn" onClick={close}>Chiudi</button><button className="btn primary" onClick={() => void check()}>Riprova</button></>}
          {(state.step === 'none' || state.step === 'checking') && <button className="btn" onClick={close}>Chiudi</button>}
          {state.step === 'installing' && <span className="muted">L'app si riavvia da sola</span>}
        </>}>
          <div className="upd">
            {state.step === 'checking' && <p role="status">Controllo in corso…</p>}
            {state.step === 'none' && <p role="status">Hai l'ultima versione: {version}.</p>}
            {state.step === 'found' && found && <>
              <p><b>open-schema {found.version}</b> <span className="muted">· ora hai la {version}</span></p>
              {found.notes && <div className="upd-notes">{found.notes}</div>}
              <p className="muted">Il Progetto viene salvato e l'app si riavvia.{running && ' Terminali e agenti aperti vengono chiusi.'}</p>
            </>}
            {state.step === 'installing' && <>
              <p role="status">{state.text}</p>
              <progress aria-label="Avanzamento" max={1} value={state.share} />
            </>}
            {state.step === 'error' && <>
              <div className="field-err" role="alert">{state.text}</div>
              <p className="muted">Puoi anche scaricarla a mano: <span className="mono upd-url">{RELEASES}</span></p>
            </>}
          </div>
        </Dialog>
      )}
    </>
  );
  return { badge, ui, open, found };
}
