import { useCallback, useEffect, useRef, useState } from 'react';
import { ArrowUpCircle, X } from 'lucide-react';
import { core, errorText, type UpdateInfo } from '../api/core';
import { progressText, releaseNotes, type Piece } from '../lib/update';
import { Dialog } from './ui';
import { tr, useLang } from '../lib/lang';

export const RELEASES = 'https://github.com/mattia33011/open-schema/releases/latest';
const line = (pieces: Piece[]) => pieces.map(({ text, as: Tag }, i) => (Tag ? <Tag key={i}>{text}</Tag> : text));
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
    setState({ step: 'installing', text: tr('Scaricamento…', 'Downloading…') });
    try {
      await core.updateInstall((p) => setState({ step: 'installing', ...progressText(p) }));
    } catch (e) { setState({ step: 'error', text: errorText(e) }); }
  };
  const l = useLang();
  const notes = found && releaseNotes(found, l);
  const busy = state?.step === 'installing';
  const close = useCallback(() => { if (!busy) setState(undefined); }, [busy]);

  const badge = version && (
    <button className={`ver${found ? ' new' : ''}`} onClick={open} title={found ? tr('Mostra l\'aggiornamento', 'Show the update') : tr('Controlla aggiornamenti', 'Check for updates')}>
      {found ? <><ArrowUpCircle size={12} />{tr('Aggiorna alla ', 'Update to ')}{found.version}</> : `v${version}`}
    </button>
  );
  const ui = (
    <>
      {found && !told && !state && (
        <div className="upd-toast" role="status">
          <ArrowUpCircle size={18} />
          <div><b>{tr('È disponibile la versione ', 'A new version is available: ')}{found.version}</b><div className="muted">{tr('Stai usando la ', 'You are using ')}{version}.</div></div>
          <button className="btn sm primary" onClick={open}>{tr('Aggiorna…', 'Update…')}</button>
          <button className="icon-btn sm" aria-label={tr('Più tardi', 'Later')} title={tr('Più tardi', 'Later')} onClick={() => setTold(true)}><X size={14} /></button>
        </div>
      )}
      {state && (
        <Dialog title={tr('Aggiornamenti', 'Updates')} width={460} onClose={close} footer={<>
          <span className="spacer" />
          {state.step === 'found' && <><button className="btn" onClick={close}>{tr('Più tardi', 'Later')}</button><button className="btn primary" onClick={() => void install()}>{tr('Aggiorna e riavvia', 'Update and restart')}</button></>}
          {state.step === 'error' && <><button className="btn" onClick={close}>{tr('Chiudi', 'Close')}</button><button className="btn primary" onClick={() => void check()}>{tr('Riprova', 'Try again')}</button></>}
          {(state.step === 'none' || state.step === 'checking') && <button className="btn" onClick={close}>{tr('Chiudi', 'Close')}</button>}
          {state.step === 'installing' && <span className="muted">{tr('L\'app si riavvia da sola', 'The app restarts by itself')}</span>}
        </>}>
          <div className="upd">
            {state.step === 'checking' && <p role="status">{tr('Controllo in corso…', 'Checking…')}</p>}
            {state.step === 'none' && <p role="status">{tr('Hai l\'ultima versione: ', 'You have the latest version: ')}{version}.</p>}
            {state.step === 'found' && found && <>
              <p><b>open-schema {found.version}</b> <span className="muted">{tr('· ora hai la ', '· you now have ')}{version}</span></p>
              {notes && (
                <div className="upd-notes" role="region" aria-label={tr('Novità', 'What\'s new')} lang={notes.lang} tabIndex={0}>
                  {notes.blocks.map((b, i) => ('items' in b ? <ul key={i}>{b.items.map((x, j) => <li key={j}>{line(x)}</li>)}</ul> : <p key={i}>{line(b.text)}</p>))}
                </div>
              )}
              <p className="muted">{tr('Il Progetto viene salvato e l\'app si riavvia.', 'The Project is saved and the app restarts.')}{running && tr(' Terminali e agenti aperti vengono chiusi.', ' Open terminals and agents are closed.')}</p>
            </>}
            {state.step === 'installing' && <>
              <p role="status">{state.text}</p>
              <progress aria-label={tr('Avanzamento', 'Progress')} max={1} value={state.share} />
            </>}
            {state.step === 'error' && <>
              <div className="field-err" role="alert">{state.text}</div>
              <p className="muted">{tr('Puoi anche scaricarla a mano: ', 'You can also download it by hand: ')}<span className="mono upd-url">{RELEASES}</span></p>
            </>}
          </div>
        </Dialog>
      )}
    </>
  );
  return { badge, ui, open, found };
}
