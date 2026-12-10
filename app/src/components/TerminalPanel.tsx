import { useEffect, useRef, useState } from 'react';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { WebglAddon } from '@xterm/addon-webgl';
import '@xterm/xterm/css/xterm.css';
import { PanelBottom, PanelRight, Plus, Sparkles, X } from 'lucide-react';
import { core, errorText, type AgentRow } from '../api/core';
import { Menu } from './ui';

export type Dock = 'bottom' | 'right';
type Tab = { key: number; title: string; launch: string | null; analyze?: string[] };
/** Agents to start in new tabs; a new `n` asks again. */
export type Launch = { n: number; list: { title: string; launch: string; analyze?: string[] }[] };

/** One shell (or agent) in a PTY of the core, drawn by xterm.js (WebGL, DOM if WebGL is lost). */
function TermView({ launch, analyze, active, onError }: { launch: string | null; analyze?: string[]; active: boolean; onError: (e: string) => void }) {
  const host = useRef<HTMLDivElement>(null);
  const fit = useRef<FitAddon>(undefined);
  useEffect(() => {
    const css = getComputedStyle(document.documentElement);
    const term = new Terminal({
      fontFamily: css.getPropertyValue('--mono'), fontSize: 12, cursorBlink: true, scrollback: 5000,
      theme: { background: css.getPropertyValue('--panel').trim(), foreground: css.getPropertyValue('--text').trim() },
    });
    const f = new FitAddon();
    fit.current = f;
    term.loadAddon(f);
    term.open(host.current!);
    try {
      const gl = new WebglAddon();
      gl.onContextLoss(() => gl.dispose()); // xterm goes back to its DOM renderer
      term.loadAddon(gl);
    } catch { /* no WebGL: DOM renderer */ }
    try { f.fit(); } catch { /* hidden: fitted when shown */ }
    let id: number | undefined;
    let closed = false;
    const started = core.termOpen(term.cols, term.rows, launch, (e) => {
      if (e.kind === 'data') term.write(e.data);
      else term.write('\r\n\x1b[2m[processo terminato]\x1b[0m\r\n');
    }, analyze);
    started.then((n) => { id = n; if (closed) void core.termClose(n); }, (e) => { term.write(`\x1b[31m${errorText(e)}\x1b[0m\r\n`); onError(errorText(e)); });
    const input = term.onData((d) => { if (id !== undefined) void core.termWrite(id, d).catch(() => {}); });
    const resized = term.onResize(({ cols, rows }) => { if (id !== undefined) void core.termResize(id, cols, rows).catch(() => {}); });
    const ro = new ResizeObserver(() => { try { f.fit(); } catch { /* not laid out */ } });
    ro.observe(host.current!);
    return () => {
      closed = true;
      ro.disconnect();
      input.dispose();
      resized.dispose();
      if (id !== undefined) void core.termClose(id);
      term.dispose();
    };
    // One PTY per mounted tab: launch never changes for a tab.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  useEffect(() => { if (active) { try { fit.current?.fit(); } catch { /* not laid out */ } } }, [active]);
  return <div ref={host} className="term-view" hidden={!active} data-testid="term-view" />;
}

/** The terminal panel (SPEC §7.2): tabs, "+", "Avvia agente…", dock bottom or right. Hidden, not
 * closed, when the user closes the panel: its shells keep running until their tab is closed. */
export function TerminalPanel({ visible, dock, onDock, onHide, onError, agents, request }: {
  visible: boolean; dock: Dock; onDock: (d: Dock) => void; onHide: () => void; onError: (e: string) => void; agents: AgentRow[]; request?: Launch;
}) {
  // Opened for an agent: its tabs, no extra shell.
  const first = (): Tab[] => (request ? request.list.map((r, i) => ({ key: i + 1, ...r })) : [{ key: 1, title: 'Shell', launch: null }]);
  const [tabs, setTabs] = useState<Tab[]>(first);
  const [active, setActive] = useState(() => first().at(-1)!.key);
  const next = useRef(first().length + 1);
  const handled = useRef(request?.n);
  const add = (title: string, launch: string | null, analyze?: string[]) => {
    const key = next.current++;
    setTabs((t) => [...t, { key, title, launch, analyze }]);
    setActive(key);
  };
  const close = (key: number) => {
    const rest = tabs.filter((t) => t.key !== key);
    setTabs(rest);
    if (!rest.length) onHide();
    else if (key === active) setActive(rest[rest.length - 1].key);
  };
  useEffect(() => {
    if (!request || request.n === handled.current) return;
    handled.current = request.n;
    request.list.forEach((r) => add(r.title, r.launch, r.analyze));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [request]);
  // The panel was hidden after its last tab closed: showing it again starts a shell.
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(() => { if (visible && !tabs.length) add('Shell', null); }, [visible, tabs.length]);
  const found = agents.filter((a) => a.found);
  return (
    <section className="term-panel" aria-label="Terminale" hidden={!visible}>
      <div className="term-tabs" role="tablist">
        {tabs.map((t) => (
          <div key={t.key} role="tab" aria-selected={t.key === active} className={`term-tab${t.key === active ? ' on' : ''}`} onClick={() => setActive(t.key)}>
            <span>{t.title}</span>
            <button className="icon-btn xs" aria-label={`Chiudi ${t.title}`} onClick={(e) => { e.stopPropagation(); close(t.key); }}><X size={12} /></button>
          </div>
        ))}
        <button className="icon-btn sm" aria-label="Nuovo terminale" title="Nuovo terminale" onClick={() => add('Shell', null)}><Plus size={14} /></button>
        <Menu trigger={(open) => <button className="btn sm" onClick={open} aria-haspopup="menu"><Sparkles size={13} />Avvia agente…</button>}
          items={found.length ? found.map((a) => ({ label: a.name, onClick: () => add(a.name, a.launch) })) : [{ label: 'Nessun coding agent trovato nel PATH', onClick: () => {}, disabled: true }]} />
        <span className="spacer" />
        <button className="icon-btn sm" aria-label={dock === 'bottom' ? 'Sposta a destra' : 'Sposta in basso'} title={dock === 'bottom' ? 'Sposta a destra' : 'Sposta in basso'}
          onClick={() => onDock(dock === 'bottom' ? 'right' : 'bottom')}>{dock === 'bottom' ? <PanelRight size={14} /> : <PanelBottom size={14} />}</button>
        <button className="icon-btn sm" aria-label="Nascondi terminale" onClick={onHide}><X size={14} /></button>
      </div>
      <div className="term-body">
        {tabs.map((t) => <TermView key={t.key} launch={t.launch} analyze={t.analyze} active={t.key === active} onError={onError} />)}
      </div>
    </section>
  );
}
