import { useEffect, useState } from 'react';
import { AlertTriangle, Copy, Terminal } from 'lucide-react';
import { core, errorText, type AgentRow, type AgentsStatus, type FileChange } from '../api/core';
import { Dialog } from './ui';
import { tr } from '../lib/lang';

/** For agents the app does not know: they configure themselves from `open-schema agent-setup`. */
export const OTHER_AGENT_PROMPT = 'Run `open-schema agent-setup` in this folder and follow its instructions to connect to the open-schema MCP server of this project.';

type Step = { kind: 'choose' } | { kind: 'preview'; unlink: boolean; changes: FileChange[] } | { kind: 'done'; unlink: boolean; files: string[] };

/** "Collega coding agent" (SPEC §7.3): pick the agents, see every file that changes, confirm, then
 * the manual approval steps. "Scollega" removes everything that was added. */
export function AgentsDialog({ onClose, onChanged, onLinked }: {
  onClose: () => void; onChanged: (s: AgentsStatus) => void;
  /** After "Collega": the connected agents that can run in the terminal. */
  onLinked: (agents: AgentRow[]) => void;
}) {
  const [status, setStatus] = useState<AgentsStatus>();
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [step, setStep] = useState<Step>({ kind: 'choose' });
  const [error, setError] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [copied, setCopied] = useState(false);
  const copy = () => navigator.clipboard.writeText(OTHER_AGENT_PROMPT).then(() => { setCopied(true); setError(undefined); }, () => setError(tr('Copia non riuscita: seleziona la frase e copiala a mano.', 'Copy failed: select the sentence and copy it by hand.')));

  const refresh = () => core.agentsStatus().then((s) => {
    setStatus(s);
    onChanged(s);
    // Found agents are preselected, and the ones already connected stay so.
    setPicked(new Set(s.agents.filter((a) => a.found || a.linked).map((a) => a.id)));
  }, (e) => setError(errorText(e)));
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { void refresh(); }, []);

  const run = async (f: () => Promise<void>) => {
    setBusy(true);
    setError(undefined);
    try { await f(); } catch (e) { setError(errorText(e)); } finally { setBusy(false); }
  };
  const preview = (unlink: boolean) => run(async () => setStep({ kind: 'preview', unlink, changes: await core.agentsPreview([...picked], unlink) }));
  const apply = (unlink: boolean, changes: FileChange[]) => run(async () => {
    const files = await core.agentsApply([...picked], unlink, changes);
    setStep({ kind: 'done', unlink, files });
    // Copilot's command opens VS Code, not a terminal program.
    if (!unlink) onLinked(status?.agents.filter((a) => picked.has(a.id) && a.found && a.id !== 'copilot') ?? []);
    await refresh();
  });
  const install = () => run(async () => { await core.commandInstall(); await refresh(); });

  const ids = [...picked];
  const linked = status?.agents.some((a) => a.linked);
  const chosen = status?.agents.filter((a) => picked.has(a.id)) ?? [];
  let body, footer;
  if (step.kind === 'choose') {
    body = (
      <div className="agents">
        {!status && !error && <div className="muted">{tr('Cerco i coding agent…', 'Looking for coding agents…')}</div>}
        {status?.agents.map((a) => (
          <label key={a.id} className="agent-row">
            <input type="checkbox" checked={picked.has(a.id)} onChange={(e) => { const s = new Set(picked); if (e.target.checked) s.add(a.id); else s.delete(a.id); setPicked(s); }} />
            <span className="agent-name">{a.name}</span>
            <span className="mono faint">{a.file}</span>
            <span className="spacer" />
            {a.linked ? <span className="tag added">{tr('collegato', 'connected')}</span> : a.found ? <span className="tag">{tr('trovato', 'found')}</span> : <span className="faint">{tr('non nel PATH', 'not in the PATH')}</span>}
          </label>
        ))}
        {status && (
          <div className="agent-row other">
            <span className="agent-name">{tr('Altro agente', 'Another agent')}</span>
            <span className="mono faint other-prompt" title={OTHER_AGENT_PROMPT}>{OTHER_AGENT_PROMPT}</span>
            <button className="btn sm" onClick={copy}><Copy size={13} />{copied ? tr('Copiata', 'Copied') : tr('Copia la frase', 'Copy the sentence')}</button>
          </div>
        )}
        {status && (status.command
          ? <div className="faint agents-cmd"><Terminal size={13} />{tr('Comando ', 'Command ')}<span className="mono">open-schema</span>: {status.command}</div>
          : <div className="agents-cmd warn"><AlertTriangle size={13} />{tr('Il comando ', 'The command ')}<span className="mono">open-schema</span>{tr(' non è nel PATH: gli agent non potranno avviare il server.', ' is not in the PATH: agents will not be able to start the server.')}
            <button className="btn sm" disabled={busy} onClick={install}>{tr('Installa il comando', 'Install the command')}</button></div>)}
      </div>
    );
    footer = <>
      {linked && <button className="btn danger" disabled={busy} onClick={() => preview(true)}>{tr('Scollega…', 'Disconnect…')}</button>}
      <span className="spacer" />
      <button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
      <button className="btn primary" disabled={busy || !ids.length} onClick={() => preview(false)}>{tr('Anteprima', 'Preview')}</button>
    </>;
  } else if (step.kind === 'preview') {
    body = (
      <div className="agents">
        {!step.changes.length && <div className="muted">{tr('Niente da cambiare.', 'Nothing to change.')}</div>}
        {step.changes.map((c) => (
          <details key={c.path} className="change" open={!!c.error}>
            <summary>
              <span className="mono">{c.path}</span>
              {c.error ? <span className="tag removed">{tr('non modificato', 'not changed')}</span> : c.after === null ? <span className="tag removed">{tr('eliminato', 'deleted')}</span> : c.before === null ? <span className="tag added">{tr('nuovo', 'new')}</span> : <span className="tag modified">{tr('modificato', 'changed')}</span>}
            </summary>
            {c.error ? <div className="field-err">{c.error}</div> : (
              <div className="feed-diff mono">
                {c.before !== null && <pre className="del" aria-label={tr('Prima', 'Before')}>{c.before}</pre>}
                {c.after !== null && <pre className="add" aria-label={tr('Dopo', 'After')}>{c.after}</pre>}
              </div>
            )}
          </details>
        ))}
      </div>
    );
    footer = <>
      <button className="btn" onClick={() => setStep({ kind: 'choose' })}>{tr('Indietro', 'Back')}</button>
      <span className="spacer" />
      {/* Already connected (nothing to write): the agents can still be started. */}
      <button className={`btn primary${step.unlink ? ' danger' : ''}`} disabled={busy || (step.changes.length > 0 && !step.changes.some((c) => !c.error)) || (step.unlink && !step.changes.length)} onClick={() => apply(step.unlink, step.changes)}>
        {step.unlink ? tr('Scollega', 'Disconnect') : step.changes.length ? tr('Scrivi i file', 'Write the files') : tr('Avvia', 'Start')}
      </button>
    </>;
  } else {
    body = (
      <div className="agents">
        <div className="muted">{step.files.length ? <>{tr('Aggiornati: ', 'Updated: ')}<span className="mono">{step.files.join(', ')}</span>.</> : tr('Nessun file modificato.', 'No file changed.')}</div>
        {!step.unlink && (
          <ol className="agent-steps">
            {chosen.map((a) => <li key={a.id}><b>{a.name}</b>: {tr(a.steps, a.steps_en)}</li>)}
          </ol>
        )}
      </div>
    );
    footer = <><span className="spacer" /><button className="btn primary" onClick={onClose}>{tr('Fatto', 'Done')}</button></>;
  }
  return (
    <Dialog width={620} title={tr('Collega coding agent', 'Connect coding agent')} onClose={onClose}
      sub={tr('Aggiunge solo la voce open-schema nei file di configurazione del Progetto e una sezione in AGENTS.md. Le configurazioni utente non vengono toccate.', 'Only adds the open-schema entry to the Project\'s configuration files and a section in AGENTS.md. User configurations are not touched.')}
      footer={<>{error && <span className="field-err" role="alert">{error}</span>}{footer}</>}>
      {body}
    </Dialog>
  );
}
