import { ArrowUpCircle, Bot, Download, ChevronDown, MoreHorizontal, Database, FileCode2, FileInput, GitCompareArrows, Redo2, RefreshCw, Sparkles, SquareTerminal, Undo2, FileDown } from 'lucide-react';
import type { ReactNode } from 'react';
import { Logo } from './Logo';
import { Menu, type MenuItem } from './ui';
import { WindowControls } from './WindowControls';
import type { AgentRow, EnvView } from '../api/core';
import { envDot } from '../lib/datasource';
import { startable } from '../lib/agents';

interface Props {
  projectName?: string;
  saving: boolean;
  canUndo: boolean;
  canRedo: boolean;
  onUndo: () => void;
  onRedo: () => void;
  onDdl?: () => void;
  onImport?: () => void;
  mode: 'diagram' | 'docs';
  onMode: (m: 'diagram' | 'docs') => void;
  onOpenOther?: () => void;
  onCloseProject?: () => void;
  theme: 'dark' | 'light';
  onTheme: (t: 'dark' | 'light') => void;
  onUpdates: () => void;
  /** Agent panel: undefined = nothing in it, so the button asks which agent to start. */
  agentPanel?: 'shown' | 'hidden';
  onAgentPanel: () => void;
  agentBusy?: boolean;
  /** Changes waiting for a review. */
  toReview?: number;
  agents: AgentRow[];
  /** Reads again which agents are installed, when the list opens. */
  onAgentList: () => void;
  onAgentStart: (a: AgentRow) => void;
  onShell: () => void;
  onAgents?: () => void;
  /** Project environments with their datasource; `datasources` maps an id to its label. */
  envs?: EnvView[];
  env?: EnvView;
  datasources?: Record<string, string>;
  onEnv?: (name: string) => void;
  onDatasources?: () => void;
  onSync?: () => void;
  onDiff?: () => void;
  /** The Git menu (components/Git.tsx). */
  git?: ReactNode;
  onExportDocs?: () => void;
  /** What "Esporta" offers in the "..." menu. */
  exports?: MenuItem[];
  /** Analysis by a coding agent: absent when none is linked; `agents` empty when none can start it. */
  analysis?: { label: string; agents: { id: string; name: string }[]; last?: string; onStart: (id: string) => void };
}

export function TopBar(p: Props) {
  const runnable = p.agents.filter(startable), analysis = p.analysis;
  const status = p.toReview ? `${p.toReview} da rivedere` : p.agentBusy ? 'Al lavoro' : undefined;
  return (
    <header className="topbar" data-tauri-drag-region>
      <div className="brand" data-tauri-drag-region><Logo size={22} />{!p.projectName && <span className="brand-t">open-schema</span>}</div>
      {p.projectName && (
        <>
          <Menu trigger={(open) => (
            <button className="link" style={{ color: 'var(--text)', fontSize: 12.5 }} onClick={open} aria-haspopup="menu">
              <span className="proj-name">{p.projectName}</span><ChevronDown size={13} className="faint" />
            </button>
          )} items={[
            ...(p.onOpenOther ? [{ label: 'Apri un altro Progetto…', onClick: p.onOpenOther }] : []),
            ...(p.onCloseProject ? [{ label: 'Chiudi Progetto', onClick: p.onCloseProject }] : []),
          ]} />
          <span className="faint saved" style={{ fontSize: 11.5 }} aria-live="polite">{p.saving && 'Salvataggio…'}</span>
          <div className="seg" role="tablist" aria-label="Vista" style={{ marginLeft: 8 }}>
            {([['diagram', 'Diagramma'], ['docs', 'Documentazione']] as const).map(([v, label]) => (
              <button key={v} role="tab" aria-selected={p.mode === v} className={p.mode === v ? 'on' : ''} onClick={() => p.onMode(v)}>{label}</button>
            ))}
          </div>
        </>
      )}
      <div className="spacer" data-tauri-drag-region />
      {p.projectName && (
        <>
          <div style={{ display: 'flex', gap: 2 }}>
            <button className="icon-btn" aria-label="Annulla" title="Annulla (Ctrl+Z)" disabled={!p.canUndo} onClick={p.onUndo}><Undo2 size={15} /></button>
            <button className="icon-btn" aria-label="Ripeti" title="Ripeti (Ctrl+Shift+Z)" disabled={!p.canRedo} onClick={p.onRedo}><Redo2 size={15} /></button>
          </div>
          <span className="vsep" />
          {p.mode === 'docs' && p.onExportDocs && <button className="btn" onClick={p.onExportDocs} title="Un solo file HTML da aprire offline"><FileDown size={14} />Esporta HTML</button>}
          {p.git}
          <Menu label="Ambiente" trigger={(open) => (
            <button className="btn env-chip" aria-haspopup="menu" aria-label="Ambiente" onClick={open}>
              {p.env && <span className="dot" style={{ background: envDot(p.env) }} aria-hidden />}
              <span className="env-name">{p.env ? p.env.name : 'Ambiente'}</span>
              <span className="muted env-ds">{p.env?.datasource ? p.datasources?.[p.env.datasource] ?? p.env.datasource : 'Collega un datasource'}</span>
              <ChevronDown size={13} className="faint" />
            </button>
          )} items={[
            ...(p.envs ?? []).map((e) => ({ label: <><span className="dot" style={{ background: envDot(e), display: 'inline-block', marginRight: 6 }} aria-hidden />{e.name}</>, checked: e.name === p.env?.name, onClick: () => p.onEnv?.(e.name) })),
            ...(p.envs?.length ? ['sep' as const] : []),
            { label: 'Datasource…', onClick: () => p.onDatasources?.() },
          ]} />
          <span className="split">
            <button className="btn primary" aria-label="Sincronizza" disabled={!p.env?.datasource} title={p.env?.datasource ? 'Sincronizza Progetto e database, in una delle due direzioni' : 'Collega un datasource a questo ambiente (Datasource…)'} onClick={p.onSync}><RefreshCw size={14} />Sincronizza</button>
            <Menu align="right" label="Opzioni di sincronizzazione" trigger={(open) => <button className="btn primary split-more" aria-label="Opzioni di sincronizzazione" aria-haspopup="menu" onClick={open}><ChevronDown size={14} /></button>}
              items={[
                { label: <><GitCompareArrows size={13} />Confronta con il database</>, disabled: !p.env?.datasource, title: p.env?.datasource ? 'Mostra le differenze tra Progetto e database' : 'Collega un datasource a questo ambiente (Datasource…)', onClick: () => p.onDiff?.() },
                ...(p.onDdl ? [{ label: <><FileCode2 size={13} />DDL completo</>, onClick: p.onDdl }] : []),
              ]} />
          </span>
          <Menu align="right" label="Quale agente?" trigger={(open) => p.agentPanel ? (
            <button className={`btn agent-btn${p.agentPanel === 'shown' || status ? ' on' : ''}`} aria-label={status ? `Agente: ${status}` : 'Agente'} aria-pressed={p.agentPanel === 'shown'} title={p.agentPanel === 'shown' ? "Nascondi l'agente (continua a lavorare)" : "Mostra l'agente"} onClick={p.onAgentPanel}><Sparkles size={14} /><span className="agent-t">{status ?? 'Agente'}</span></button>
          ) : (
            <button className="btn agent-btn" aria-label="Agente" aria-haspopup="menu" title="Avvia un agente AI sul Progetto" onClick={() => { p.onAgentList(); open(); }}><Sparkles size={14} /><span className="agent-t">Agente</span></button>
          )} items={[
            { heading: 'Quale agente?' },
            ...(runnable.length ? runnable.map((a) => ({
              label: <>{a.name}{!a.linked && <span className="faint agent-off">non collegato</span>}</>,
              title: a.linked ? undefined : 'Si avvia, ma senza gli strumenti di open-schema. Usa "Collega coding agent" per darglieli.',
              onClick: () => p.onAgentStart(a),
            })) : [{ label: 'Nessun coding agent trovato nel PATH', onClick: () => {}, disabled: true }]),
            'sep',
            ...(p.onAgents ? [{ label: <><Bot size={13} />Collega coding agent…</>, onClick: p.onAgents }] : []),
            { label: <><SquareTerminal size={13} />Solo terminale</>, onClick: p.onShell },
          ]} />
          <Menu align="right" label="Altre azioni" trigger={(open) => <button className="icon-btn" aria-label="Altre azioni" title="Altre azioni" aria-haspopup="menu" onClick={open}><MoreHorizontal size={15} /></button>}
            items={[
              ...(p.exports?.length ? [{ sub: 'Esporta', icon: <Download size={13} />, items: p.exports }] : []),
              ...(p.onImport ? [{ label: <><FileInput size={13} />Importa DDL…</>, title: 'DDL da MySQL, MariaDB, SQL Server o SQLite. Puoi anche incollarlo o trascinare un file .sql sul diagramma.', onClick: p.onImport }] : []),
              ...(analysis ? [analysis.agents.length > 1
                ? { sub: analysis.label, icon: <Sparkles size={13} />, items: [{ heading: 'Con quale agente?' }, ...analysis.agents.map((a) => ({ label: a.name, checked: a.id === analysis.last, onClick: () => analysis.onStart(a.id) }))] }
                : { label: <><Sparkles size={13} />{analysis.label}</>, disabled: !analysis.agents.length, title: analysis.agents.length ? `Chiedi a ${analysis.agents[0].name} come migliorare le prestazioni` : 'Nessun agente collegato è installato o accetta un prompt iniziale', onClick: () => analysis.onStart(analysis.agents[0].id) }] : []),
              'sep',
              ...(p.onDatasources ? [{ label: <><Database size={13} />Datasource…</>, onClick: p.onDatasources }] : []),
              ...(p.onAgents ? [{ label: <><Bot size={13} />Collega coding agent</>, onClick: p.onAgents }] : []),
              'sep',
              { label: 'Tema scuro', checked: p.theme === 'dark', onClick: () => p.onTheme('dark') },
              { label: 'Tema chiaro', checked: p.theme === 'light', onClick: () => p.onTheme('light') },
              'sep',
              { label: <><ArrowUpCircle size={13} />Controlla aggiornamenti…</>, onClick: p.onUpdates },
            ]} />
        </>
      )}
      <WindowControls />
    </header>
  );
}
