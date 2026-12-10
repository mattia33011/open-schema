import { ArrowDownToLine, Bot, ChevronDown, MoreHorizontal, Database, FileCode2, FileInput, GitCompareArrows, Maximize, Minus, Moon, Plus, Redo2, Sun, SquareTerminal, Undo2, FileDown } from 'lucide-react';
import type { ReactNode } from 'react';
import { useReactFlow, useViewport } from '@xyflow/react';
import { Logo } from './Logo';
import { Menu } from './ui';
import { POP_STYLES, type PopStyle } from '../lib/appearance';
import { WindowControls } from './WindowControls';
import type { EnvView } from '../api/core';
import { envDot } from '../lib/datasource';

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
  /** Look of menus, dialogs and tooltips (SPEC §11). */
  popStyle: PopStyle;
  onPopStyle: (s: PopStyle) => void;
  onTerminal?: () => void;
  terminalOn?: boolean;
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
}

function Zoom() {
  const rf = useReactFlow();
  const { zoom } = useViewport();
  return (
    <div className="zoom">
      <button className="icon-btn" aria-label="Riduci zoom" onClick={() => rf.zoomOut()}><Minus size={14} /></button>
      <span className="zoom-val">{Math.round(zoom * 100)}%</span>
      <button className="icon-btn" aria-label="Aumenta zoom" onClick={() => rf.zoomIn()}><Plus size={14} /></button>
      <span className="vsep" style={{ height: 16 }} />
      <button className="icon-btn" aria-label="Adatta alla vista" onClick={() => rf.fitView({ padding: 0.1 })}><Maximize size={14} /></button>
    </div>
  );
}

export function TopBar(p: Props) {
  return (
    <header className="topbar" data-tauri-drag-region>
      <div className="brand" data-tauri-drag-region><Logo size={22} /><span className="brand-t">open-schema</span></div>
      {p.projectName && (
        <>
          <span className="faint">/</span>
          <Menu trigger={(open) => (
            <button className="link" style={{ color: 'var(--text)', fontSize: 12.5 }} onClick={open} aria-haspopup="menu">
              <span className="proj-name">{p.projectName}</span><ChevronDown size={13} className="faint" />
            </button>
          )} items={[
            ...(p.onOpenOther ? [{ label: 'Apri un altro Progetto…', onClick: p.onOpenOther }] : []),
            ...(p.onCloseProject ? [{ label: 'Chiudi Progetto', onClick: p.onCloseProject }] : []),
          ]} />
          <span className="faint saved" style={{ fontSize: 11.5 }} aria-live="polite">{p.saving ? 'Salvataggio…' : 'Salvato'}</span>
          <div className="seg" role="tablist" aria-label="Vista" style={{ marginLeft: 8 }}>
            {([['diagram', 'Diagramma'], ['docs', 'Documentazione']] as const).map(([v, label]) => (
              <button key={v} role="tab" aria-selected={p.mode === v} className={p.mode === v ? 'on' : ''} onClick={() => p.onMode(v)}>{label}</button>
            ))}
          </div>
        </>
      )}
      <div className="spacer" data-tauri-drag-region />
      <Menu align="right" label="Aspetto" trigger={(open) => (
        <button className="icon-btn" aria-label="Aspetto" title="Tema e stile dei menu" aria-haspopup="menu" onClick={open}>{p.theme === 'dark' ? <Moon size={15} /> : <Sun size={15} />}</button>
      )} items={[
        { label: 'Tema scuro', checked: p.theme === 'dark', onClick: () => p.onTheme('dark') },
        { label: 'Tema chiaro', checked: p.theme === 'light', onClick: () => p.onTheme('light') },
        'sep',
        ...POP_STYLES.map(([v, label]) => ({ label: `Menu ${label}`, checked: p.popStyle === v, onClick: () => p.onPopStyle(v) })),
      ]} />
      {p.projectName && (
        <>
          <div style={{ display: 'flex', gap: 2 }}>
            <button className="icon-btn" aria-label="Annulla" title="Annulla (Ctrl+Z)" disabled={!p.canUndo} onClick={p.onUndo}><Undo2 size={15} /></button>
            <button className="icon-btn" aria-label="Ripeti" title="Ripeti (Ctrl+Shift+Z)" disabled={!p.canRedo} onClick={p.onRedo}><Redo2 size={15} /></button>
          </div>
          <Zoom />
          <span className="vsep" />
          <button className="btn tb-wide" aria-label="Importa" onClick={p.onImport} title="DDL da MySQL, MariaDB, SQL Server o SQLite. Puoi anche incollarlo o trascinare un file .sql sul diagramma."><FileInput size={14} /><span className="lbl">Importa</span></button>
          <button className="btn tb-wide" aria-label="DDL completo" title="DDL completo" onClick={p.onDdl}><FileCode2 size={14} /><span className="lbl">DDL completo</span></button>
          {p.mode === 'docs' && p.onExportDocs && <button className="btn tb-wide" onClick={p.onExportDocs} title="Un solo file HTML da aprire offline"><FileDown size={14} />Esporta HTML</button>}
          {p.git}
          <span className="vsep" />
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
          {([['Sincronizza', 'Sincronizza Progetto e database, in una delle due direzioni', ArrowDownToLine, p.onSync], ['Confronta', 'Mostra le differenze tra Progetto e database', GitCompareArrows, p.onDiff]] as const).map(([name, tip, Icon, on]) => (
            <button key={name} className="btn" aria-label={name} disabled={!p.env?.datasource} title={p.env?.datasource ? tip : 'Collega un datasource a questo ambiente (Datasource…)'} onClick={on}><Icon size={14} /><span className="lbl-sm">{name}</span></button>
          ))}
          <button className="icon-btn tb-wide" aria-label="Datasource" title="Datasource…" onClick={p.onDatasources}><Database size={15} /></button>
          <span className="vsep" />
          {/* Narrow windows: the less used actions move here instead of being cut off. */}
          <span className="tb-more">
            <Menu align="right" label="Altre azioni" trigger={(open) => <button className="icon-btn" aria-label="Altre azioni" title="Altre azioni" aria-haspopup="menu" onClick={open}><MoreHorizontal size={15} /></button>}
              items={[
                ...(p.onImport ? [{ label: <><FileInput size={13} />Importa…</>, onClick: p.onImport }] : []),
                ...(p.onDdl ? [{ label: <><FileCode2 size={13} />DDL completo</>, onClick: p.onDdl }] : []),
                ...(p.mode === 'docs' && p.onExportDocs ? [{ label: <><FileDown size={13} />Esporta HTML</>, onClick: p.onExportDocs }] : []),
                ...(p.onDatasources ? [{ label: <><Database size={13} />Datasource…</>, onClick: p.onDatasources }] : []),
                ...(p.onAgents ? [{ label: <><Bot size={13} />Collega coding agent</>, onClick: p.onAgents }] : []),
              ]} />
          </span>
          <button className="btn tb-wide" aria-label="Collega coding agent" onClick={p.onAgents} title="Configura Claude Code, Codex, Gemini, Cursor, opencode o Copilot per usare open-schema"><Bot size={14} /><span className="lbl">Collega coding agent</span></button>
          <button className={`icon-btn${p.terminalOn ? ' on' : ''}`} aria-pressed={!!p.terminalOn} aria-label="Terminale" title="Terminale" onClick={p.onTerminal}><SquareTerminal size={15} /></button>
        </>
      )}
      <WindowControls />
    </header>
  );
}
