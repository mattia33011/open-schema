import { ArrowUpCircle, Bot, Download, ChevronDown, MoreHorizontal, Database, Layers, FileCode2, FileInput, GitCompareArrows, Languages, Redo2, RefreshCw, Sparkles, SquareTerminal, Undo2, FileDown } from 'lucide-react';
import type { ReactNode } from 'react';
import { Logo } from './Logo';
import { Menu, type MenuItem } from './ui';
import { WindowControls } from './WindowControls';
import { useSystemButtons } from './windowChrome';
import type { AgentRow, EnvView } from '../api/core';
import { envDot } from '../lib/datasource';
import { startable } from '../lib/agents';
import { tr, type Lang } from '../lib/lang';
import { langItems } from './langItems';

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
  lang: Lang;
  onLang: (l: Lang) => void;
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
  /** The datasources the current environment can use, and how to give it one (null = none). */
  linkable?: { id: string; label: string }[];
  onLink?: (id: string | null) => void;
  onDatasources?: () => void;
  onEnvironments?: () => void;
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
  const systemButtons = useSystemButtons();
  const status = p.toReview ? tr('{0} da rivedere', '{0} to review', p.toReview) : p.agentBusy ? tr('Al lavoro', 'Working') : undefined;
  const dsName = p.env?.datasource ? p.datasources?.[p.env.datasource] ?? p.env.datasource : tr('Collega un datasource', 'Connect a datasource');
  return (
    <header className={`topbar${systemButtons ? ' system-buttons' : ''}`} data-tauri-drag-region>
      <div className="brand" data-tauri-drag-region><Logo size={22} />{!p.projectName && <span className="brand-t">open-schema</span>}</div>
      {p.projectName && (
        <>
          <Menu trigger={(open) => (
            <button className="link" style={{ color: 'var(--text)', fontSize: 12.5 }} onClick={open} aria-haspopup="menu">
              <span className="proj-name">{p.projectName}</span><ChevronDown size={13} className="faint" />
            </button>
          )} items={[
            ...(p.onOpenOther ? [{ label: tr('Apri un altro Progetto…', 'Open another Project…'), onClick: p.onOpenOther }] : []),
            ...(p.onCloseProject ? [{ label: tr('Chiudi Progetto', 'Close Project'), onClick: p.onCloseProject }] : []),
          ]} />
          <span className="faint saved" style={{ fontSize: 11.5 }} aria-live="polite">{p.saving && tr('Salvataggio…', 'Saving…')}</span>
          <div className="seg" role="tablist" aria-label={tr('Vista', 'View')} style={{ marginLeft: 8 }}>
            {([['diagram', tr('Diagramma', 'Diagram')], ['docs', tr('Documentazione', 'Documentation')]] as const).map(([v, label]) => (
              <button key={v} role="tab" aria-selected={p.mode === v} className={p.mode === v ? 'on' : ''} onClick={() => p.onMode(v)}>{label}</button>
            ))}
          </div>
        </>
      )}
      <div className="spacer" data-tauri-drag-region />
      {p.projectName && (
        <>
          <div style={{ display: 'flex', gap: 2 }}>
            <button className="icon-btn" aria-label={tr('Annulla', 'Undo')} title={tr('Annulla (Ctrl+Z)', 'Undo (Ctrl+Z)')} disabled={!p.canUndo} onClick={p.onUndo}><Undo2 size={15} /></button>
            <button className="icon-btn" aria-label={tr('Ripeti', 'Redo')} title={tr('Ripeti (Ctrl+Shift+Z)', 'Redo (Ctrl+Shift+Z)')} disabled={!p.canRedo} onClick={p.onRedo}><Redo2 size={15} /></button>
          </div>
          <span className="vsep" />
          {p.mode === 'docs' && p.onExportDocs && <button className="btn" onClick={p.onExportDocs} title={tr('Un solo file HTML da aprire offline', 'A single HTML file to open offline')}><FileDown size={14} />{tr('Esporta HTML', 'Export HTML')}</button>}
          {p.git}
          <Menu label={tr('Ambiente', 'Environment')} trigger={(open) => (
            <button className={`btn env-chip${p.env && !p.env.datasource ? ' todo' : ''}`} aria-haspopup="menu" aria-label={tr('Ambiente', 'Environment')} title={dsName} onClick={open}>
              {p.env && <span className="dot" style={{ background: envDot(p.env) }} aria-hidden />}
              <span className="env-name">{p.env ? p.env.name : tr('Ambiente', 'Environment')}</span>
              <span className="muted env-ds">{dsName}</span>
              <ChevronDown size={13} className="faint" />
            </button>
          )} items={[
            ...(p.envs ?? []).map((e) => ({ label: <><span className="dot" style={{ background: envDot(e), display: 'inline-block', marginRight: 6 }} aria-hidden />{e.name}<span className="faint menu-ds">{e.datasource ? p.datasources?.[e.datasource] ?? e.datasource : tr('nessun datasource', 'no datasource')}</span></>, checked: e.name === p.env?.name, onClick: () => p.onEnv?.(e.name) })),
            ...(p.envs?.length ? ['sep' as const] : []),
            ...(p.env && p.linkable?.length ? [
              { heading: tr('Datasource per {0}', 'Datasource for {0}', p.env.name) },
              ...p.linkable.map((d) => ({ label: d.label, checked: d.id === p.env!.datasource, onClick: () => p.onLink?.(d.id) })),
              'sep' as const,
            ] : []),
            { label: tr('Gestisci ambienti…', 'Manage environments…'), onClick: () => p.onEnvironments?.() },
            { label: 'Datasource…', onClick: () => p.onDatasources?.() },
          ]} />
          <span className="split">
            <button className="btn primary" aria-label={tr('Sincronizza', 'Synchronize')} disabled={!p.env?.datasource} title={p.env?.datasource ? tr('Sincronizza Progetto e database, in una delle due direzioni', 'Synchronize Project and database, in either direction') : tr('Collega un datasource a questo ambiente (Datasource…)', 'Connect a datasource to this environment (Datasource…)')} onClick={p.onSync}><RefreshCw size={14} />{tr('Sincronizza', 'Synchronize')}</button>
            <Menu align="right" label={tr('Opzioni di sincronizzazione', 'Synchronization options')} trigger={(open) => <button className="btn primary split-more" aria-label={tr('Opzioni di sincronizzazione', 'Synchronization options')} aria-haspopup="menu" onClick={open}><ChevronDown size={14} /></button>}
              items={[
                { label: <><GitCompareArrows size={13} />{tr('Confronta con il database', 'Compare with the database')}</>, disabled: !p.env?.datasource, title: p.env?.datasource ? tr('Mostra le differenze tra Progetto e database', 'Shows the differences between Project and database') : tr('Collega un datasource a questo ambiente (Datasource…)', 'Connect a datasource to this environment (Datasource…)'), onClick: () => p.onDiff?.() },
                ...(p.onDdl ? [{ label: <><FileCode2 size={13} />{tr('DDL completo', 'Full DDL')}</>, onClick: p.onDdl }] : []),
              ]} />
          </span>
          <Menu align="right" label={tr('Quale agente?', 'Which agent?')} trigger={(open) => p.agentPanel ? (
            <button className={`btn agent-btn${p.agentPanel === 'shown' || status ? ' on' : ''}`} aria-label={status ? tr('Agente: {0}', 'Agent: {0}', status) : tr('Agente', 'Agent')} aria-pressed={p.agentPanel === 'shown'} title={p.agentPanel === 'shown' ? tr('Nascondi l\'agente (continua a lavorare)', 'Hide the agent (it keeps working)') : tr('Mostra l\'agente', 'Show the agent')} onClick={p.onAgentPanel}><Sparkles size={14} /><span className="agent-t">{status ?? tr('Agente', 'Agent')}</span></button>
          ) : (
            <button className="btn agent-btn" aria-label={tr('Agente', 'Agent')} aria-haspopup="menu" title={tr('Avvia un agente AI sul Progetto', 'Start an AI agent on the Project')} onClick={() => { p.onAgentList(); open(); }}><Sparkles size={14} /><span className="agent-t">{tr('Agente', 'Agent')}</span></button>
          )} items={[
            { heading: tr('Quale agente?', 'Which agent?') },
            ...(runnable.length ? runnable.map((a) => ({
              label: <>{a.name}{!a.linked && <span className="faint agent-off">{tr('non collegato', 'not connected')}</span>}</>,
              title: a.linked ? undefined : tr('Si avvia, ma senza gli strumenti di open-schema. Usa "Collega coding agent" per darglieli.', 'It starts, but without the open-schema tools. Use "Connect coding agent" to give it those.'),
              onClick: () => p.onAgentStart(a),
            })) : [{ label: tr('Nessun coding agent trovato nel PATH', 'No coding agent found in the PATH'), onClick: () => {}, disabled: true }]),
            'sep',
            ...(p.onAgents ? [{ label: <><Bot size={13} />{tr('Collega coding agent…', 'Connect coding agent…')}</>, onClick: p.onAgents }] : []),
            { label: <><SquareTerminal size={13} />{tr('Solo terminale', 'Terminal only')}</>, onClick: p.onShell },
          ]} />
          <Menu align="right" label={tr('Altre azioni', 'More actions')} trigger={(open) => <button className="icon-btn" aria-label={tr('Altre azioni', 'More actions')} title={tr('Altre azioni', 'More actions')} aria-haspopup="menu" onClick={open}><MoreHorizontal size={15} /></button>}
            items={[
              ...(p.exports?.length ? [{ sub: tr('Esporta', 'Export'), icon: <Download size={13} />, items: p.exports }] : []),
              ...(p.onImport ? [{ label: <><FileInput size={13} />{tr('Importa DDL…', 'Import DDL…')}</>, title: tr('DDL da MySQL, MariaDB, SQL Server o SQLite. Puoi anche incollarlo o trascinare un file .sql sul diagramma.', 'DDL from MySQL, MariaDB, SQL Server or SQLite. You can also paste it, or drop a .sql file on the diagram.'), onClick: p.onImport }] : []),
              ...(analysis ? [analysis.agents.length > 1
                ? { sub: analysis.label, icon: <Sparkles size={13} />, items: [{ heading: tr('Con quale agente?', 'With which agent?') }, ...analysis.agents.map((a) => ({ label: a.name, checked: a.id === analysis.last, onClick: () => analysis.onStart(a.id) }))] }
                : { label: <><Sparkles size={13} />{analysis.label}</>, disabled: !analysis.agents.length, title: analysis.agents.length ? tr('Chiedi a {0} come migliorare le prestazioni', 'Ask {0} how to improve performance', analysis.agents[0].name) : tr('Nessun agente collegato è installato o accetta un prompt iniziale', 'No connected agent is installed or accepts an initial prompt'), onClick: () => analysis.onStart(analysis.agents[0].id) }] : []),
              'sep',
              ...(p.onDatasources ? [{ label: <><Database size={13} />Datasource…</>, onClick: p.onDatasources }] : []),
              ...(p.onEnvironments ? [{ label: <><Layers size={13} />{tr('Ambienti…', 'Environments…')}</>, onClick: p.onEnvironments }] : []),
              ...(p.onAgents ? [{ label: <><Bot size={13} />{tr('Collega coding agent', 'Connect coding agent')}</>, onClick: p.onAgents }] : []),
              'sep',
              { label: tr('Tema scuro', 'Dark theme'), checked: p.theme === 'dark', onClick: () => p.onTheme('dark') },
              { label: tr('Tema chiaro', 'Light theme'), checked: p.theme === 'light', onClick: () => p.onTheme('light') },
              { sub: tr('Lingua', 'Language'), icon: <Languages size={13} />, items: langItems(p.lang, p.onLang) },
              'sep',
              { label: <><ArrowUpCircle size={13} />{tr('Controlla aggiornamenti…', 'Check for updates…')}</>, onClick: p.onUpdates },
            ]} />
        </>
      )}
      <WindowControls />
    </header>
  );
}
