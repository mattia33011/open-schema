import { useEffect, useRef, useState, type ReactNode } from 'react';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import { WebglAddon } from '@xterm/addon-webgl';
import '@xterm/xterm/css/xterm.css';
import { ChevronDown, PanelBottom, PanelRight, Sparkles, SquareTerminal, X } from 'lucide-react';
import { core, errorText, type AgentRow } from '../api/core';
import { startable } from '../lib/agents';
import { Menu } from './ui';
import { tr } from '../lib/lang';

export type Dock = 'bottom' | 'right';
type Tab = { key: number; title: string; launch: string | null; analyze?: string[] };
/** Agents (or plain shells, `launch: null`) to start in new tabs; a new `n` asks again. */
export type Launch = { n: number; list: { title: string; launch: string | null; analyze?: string[] }[] };

/** One shell (or agent) in a PTY of the core, drawn by xterm.js (WebGL, DOM if WebGL is lost). */
function TermView({ launch, analyze, active, focused, onError, onBusy }: { launch: string | null; analyze?: string[]; active: boolean; focused: boolean; onError: (e: string) => void; onBusy: (busy: boolean) => void }) {
  const host = useRef<HTMLDivElement>(null);
  const fit = useRef<FitAddon>(undefined);
  const xterm = useRef<Terminal>(undefined);
  useEffect(() => {
    const css = getComputedStyle(document.documentElement);
    const colors = () => { const v = (n: string) => css.getPropertyValue(n).trim(); return { background: v('--panel-2'), foreground: v('--text'), cursor: v('--text'), cursorAccent: v('--panel-2') }; };
    const term = new Terminal({
      fontFamily: css.getPropertyValue('--mono'), fontSize: 12, cursorBlink: true, scrollback: 5000,
      theme: colors(),
    });
    xterm.current = term;
    // Dark / light switched while it runs.
    const themed = new MutationObserver(() => { term.options.theme = colors(); });
    themed.observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] });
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
    // An agent at work keeps writing (its spinner, at least); the echo of the keys and a redraw after a resize do not count.
    let quietUntil = 0;
    let idle: number | undefined;
    const working = () => {
      if (!launch || Date.now() < quietUntil) return;
      onBusy(true);
      window.clearTimeout(idle);
      idle = window.setTimeout(() => onBusy(false), 1500);
    };
    // One write at a time: the core runs commands in parallel, and keys sent together could swap.
    // What is typed before the shell is ready waits here too.
    let pending = '';
    let writing = false;
    const flush = async () => {
      if (writing || id === undefined) return;
      writing = true;
      while (pending && !closed) {
        const data = pending;
        pending = '';
        await core.termWrite(id, data).catch(() => {});
      }
      writing = false;
    };
    const started = core.termOpen(term.cols, term.rows, launch, (e) => {
      if (e.kind === 'data') { term.write(e.data); working(); }
      else { window.clearTimeout(idle); onBusy(false); term.write(`\r\n\x1b[2m${tr('[processo terminato]', '[process ended]')}\x1b[0m\r\n`); }
    }, analyze);
    started.then((n) => { id = n; if (closed) void core.termClose(n); else void flush(); }, (e) => { term.write(`\x1b[31m${errorText(e)}\x1b[0m\r\n`); onError(errorText(e)); });
    const input = term.onData((d) => { quietUntil = Date.now() + 400; pending += d; void flush(); });
    const resized = term.onResize(({ cols, rows }) => { quietUntil = Date.now() + 400; if (id !== undefined) void core.termResize(id, cols, rows).catch(() => {}); });
    const ro = new ResizeObserver(() => { try { f.fit(); } catch { /* not laid out */ } });
    ro.observe(host.current!);
    return () => {
      closed = true;
      themed.disconnect();
      window.clearTimeout(idle);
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
  // The keyboard goes to the shell on screen, not to the button that opened it (Space would press it again).
  useEffect(() => { if (focused) xterm.current?.focus(); }, [focused]);
  return <div ref={host} className="term-view" hidden={!active} data-testid="term-view" />;
}

/** The agent's panel (SPEC §7.2): it works on the whole Project, whatever table is selected. On top the
 * changes to review (`review`), below its terminal. Hidden, not closed, when the user closes the panel:
 * what runs in it goes on until it is closed from the menu. */
export function TerminalPanel({ visible, dock, onDock, onHide, onEmpty, onError, onBusy, agents, request, project, review }: {
  visible: boolean; dock: Dock; onDock: (d: Dock) => void; onHide: () => void; /** The last terminal was closed. */ onEmpty: () => void; onError: (e: string) => void;
  /** An agent is writing. */ onBusy: (busy: boolean) => void; agents: AgentRow[]; request?: Launch; project: string; review?: ReactNode;
}) {
  const [tabs, setTabs] = useState<Tab[]>(() => request?.list.map((r, i) => ({ key: i + 1, ...r })) ?? []);
  const [active, setActive] = useState(tabs.at(-1)?.key ?? 0);
  const [busy, setBusy] = useState<number[]>([]);
  const next = useRef(tabs.length + 1);
  const handled = useRef(request?.n);
  const add = (title: string, launch: string | null, analyze?: string[]) => {
    const key = next.current++;
    setTabs((t) => [...t, { key, title, launch, analyze }]);
    setActive(key);
  };
  const work = (key: number, on: boolean) => setBusy((b) => (b.includes(key) === on ? b : on ? [...b, key] : b.filter((x) => x !== key)));
  const close = (key: number) => {
    const rest = tabs.filter((t) => t.key !== key);
    setTabs(rest);
    work(key, false);
    if (!rest.length) onEmpty();
    else if (key === active) setActive(rest[rest.length - 1].key);
  };
  useEffect(() => {
    if (!request || request.n === handled.current) return;
    handled.current = request.n;
    request.list.forEach((r) => add(r.title, r.launch, r.analyze));
  }, [request]);
  const working = busy.length > 0;
  useEffect(() => { onBusy(working); return () => onBusy(false); }, [working, onBusy]);
  const found = agents.filter(startable);
  const current = tabs.find((t) => t.key === active);
  // A click anywhere in the panel (edges, tabs) leaves the keyboard on the shell, or the keys would become
  // shortcuts of the diagram. Not for the menu, the review, nor for buttons used by keyboard.
  const panel = useRef<HTMLElement>(null);
  const refocus = (e: React.MouseEvent) => {
    if (!e.detail || (e.target as Element).closest('[aria-haspopup], [role=menu], .rev')) return;
    requestAnimationFrame(() => panel.current?.querySelector<HTMLElement>('.term-view:not([hidden]) .xterm-helper-textarea')?.focus());
  };
  const move = dock === 'bottom' ? tr('Sposta a destra', 'Move to the right') : tr('Sposta in basso', 'Move to the bottom');
  return (
    <section ref={panel} className="term-panel" aria-label={tr('Agente', 'Agent')} hidden={!visible} onClick={refocus}>
      <div className="agent-h">
        <Sparkles size={16} className="agent-i" />
        <b>{tr('Agente', 'Agent')}</b>{working && <span className="agent-dot" role="img" aria-label={tr('Al lavoro', 'Working')} title={tr('Al lavoro', 'Working')} />}
        <span className="spacer" />
        <Menu align="right" label={tr('Agenti e terminali', 'Agents and terminals')} trigger={(open) => <button className="agent-chip" aria-label={tr('Agenti e terminali', 'Agents and terminals')} aria-haspopup="menu" onClick={open}><span>{current?.title ?? tr('Avvia agente', 'Start an agent')}</span><ChevronDown size={12} /></button>}
          items={[
            { heading: tr('Avvia', 'Start') },
            ...(found.length ? found.map((a) => ({ label: a.name, onClick: () => add(a.name, a.launch) })) : [{ label: tr('Nessun coding agent trovato nel PATH', 'No coding agent found in the PATH'), onClick: () => {}, disabled: true }]),
            { label: <><SquareTerminal size={13} />{tr('Nuovo terminale', 'New terminal')}</>, onClick: () => add('Shell', null) },
            ...(current ? ['sep' as const, { label: <><X size={13} />{tr('Chiudi ', 'Close ')}{current.title}</>, danger: true, onClick: () => close(current.key) }] : []),
          ]} />
        {current && <button className="icon-btn sm" aria-label={move} title={move} onClick={() => onDock(dock === 'bottom' ? 'right' : 'bottom')}>{dock === 'bottom' ? <PanelRight size={15} /> : <PanelBottom size={15} />}</button>}
        <button className="icon-btn sm" aria-label={tr('Nascondi agente', 'Hide agent')} title={current ? tr('Nascondi (continua a lavorare)', 'Hide (it keeps working)') : tr('Nascondi', 'Hide')} onClick={onHide}><X size={15} /></button>
      </div>
      {dock === 'right' && <div className="agent-sub muted">{tr('Lavora su tutto il progetto ', 'Works on the whole project ')}{project}</div>}
      <div className="agent-b">
        {review}
        {tabs.length > 0 && (
          <div className="term-box">
            {tabs.length > 1 && (
              <div className="term-tabs" role="tablist" aria-label={tr('Terminali aperti', 'Open terminals')}>
                {tabs.map((t) => (
                  <div key={t.key} role="tab" aria-selected={t.key === active} className={`term-tab${t.key === active ? ' on' : ''}`} onClick={() => setActive(t.key)}>
                    <span>{t.title}</span>
                    <button className="icon-btn xs" aria-label={tr('Chiudi {0}', 'Close {0}', t.title)} onClick={(e) => { e.stopPropagation(); close(t.key); }}><X size={12} /></button>
                  </div>
                ))}
              </div>
            )}
            <div className="term-body">
              {tabs.map((t) => <TermView key={t.key} launch={t.launch} analyze={t.analyze} active={t.key === active} focused={visible && t.key === active} onError={onError} onBusy={(b) => work(t.key, b)} />)}
            </div>
          </div>
        )}
      </div>
    </section>
  );
}
