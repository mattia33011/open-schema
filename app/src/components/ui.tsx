import { useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { Check, ChevronDown, ChevronLeft, ChevronRight, X } from 'lucide-react';
import { folderError } from '../lib/model';
import { tr } from '../lib/lang';

export function Dialog({ title, sub, width, onClose, children, footer }: {
  title: ReactNode; sub?: ReactNode; width: number; onClose: () => void; children: ReactNode; footer?: ReactNode;
}) {
  const titleId = useId();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);
  return (
    <div className="backdrop" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="dialog" role="dialog" aria-modal="true" aria-labelledby={titleId} style={{ width }}>
        <div className="dialog-h">
          <div style={{ flex: 1 }}>
            <h2 id={titleId} style={{ display: 'flex', alignItems: 'center', gap: 12 }}>{title}</h2>
            {sub && <div className="muted" style={{ marginTop: 6 }}>{sub}</div>}
          </div>
          <button className="icon-btn" aria-label={tr('Chiudi', 'Close')} onClick={onClose}><X size={16} /></button>
        </div>
        {children}
        {footer && <div className="dialog-f">{footer}</div>}
      </div>
    </div>
  );
}

const KW = /^(CREATE|TABLE|ALTER|COLUMN|ADD|DROP|TYPE|INDEX|UNIQUE|ON|PRIMARY|KEY|NOT|NULL|DEFAULT|REFERENCES|DELETE|UPDATE|SET|CASCADE|RESTRICT|BEGIN|COMMIT|CONSTRAINT|FOREIGN|NO|ACTION)$/;
const TY = /^(bigserial|serial|smallint|integer|bigint|numeric|real|varchar|char|text|boolean|date|time|timestamp|timestamptz|interval|uuid|jsonb?|bytea|datetime|order_status)$/;

/** Minimal SQL highlighter for the generated DDL. */
export function Sql({ text }: { text: string }) {
  if (text.trimStart().startsWith('--')) return <span className="cm">{text}</span>;
  const parts = text.split(/('[^']*'|\b\d+\b|\b[A-Za-z_]+\b)/);
  return (
    <span>
      {parts.map((p, i) => {
        if (!p) return null;
        if (p.startsWith("'")) return <span key={i} className="s">{p}</span>;
        if (/^\d+$/.test(p)) return <span key={i} className="nu">{p}</span>;
        if (KW.test(p)) return <span key={i} className="k">{p}</span>;
        if (TY.test(p)) return <span key={i} className="ty">{p}</span>;
        return p;
      })}
    </span>
  );
}

/** In-app confirmation, replaces window.confirm (which looks foreign in the undecorated window). */
export function ConfirmDialog({ title, body, confirmLabel, danger, onConfirm, onClose }: {
  title: string; body: ReactNode; confirmLabel: string; danger?: boolean; onConfirm: () => void; onClose: () => void;
}) {
  return (
    <Dialog width={460} title={title} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button>
        <button className={`btn primary${danger ? ' danger' : ''}`} autoFocus onClick={() => { onConfirm(); onClose(); }}>{confirmLabel}</button></>}>
      <div style={{ padding: '16px 20px', lineHeight: 1.6 }} className="muted">{body}</div>
    </Dialog>
  );
}


/** Asks for one line of text (a name), and optionally a folder. `check` returns an error message to show, or undefined. */
export function PromptDialog({ title, label, initial = '', confirmLabel, check, folder, onConfirm, onClose }: {
  title: string; label: string; initial?: string; confirmLabel: string; check?: (v: string) => string | undefined;
  /** Adds a "Cartella" field, with the existing folders as suggestions; its value is the second argument of `onConfirm`. */
  folder?: { initial: string; options: string[] };
  onConfirm: (v: string, folder: string) => void; onClose: () => void;
}) {
  const [v, setV] = useState(initial);
  const [f, setF] = useState(folder?.initial ?? '');
  const folderErr = folder ? folderError(f.trim()) : undefined;
  const err = v.trim() ? check?.(v) : tr('Il nome non può essere vuoto.', 'The name cannot be empty.');
  const ok = () => { if (!err && !folderErr) { onConfirm(v.trim(), f.trim()); onClose(); } };
  const enter = (e: React.KeyboardEvent) => { if (e.key === 'Enter') { e.preventDefault(); ok(); } };
  return (
    <Dialog width={420} title={title} onClose={onClose}
      footer={<><span className="spacer" /><button className="btn" onClick={onClose}>{tr('Annulla', 'Cancel')}</button><button className="btn primary" disabled={!!err || !!folderErr} onClick={ok}>{confirmLabel}</button></>}>
      <label style={{ display: 'grid', gap: 6, padding: '16px 20px' }}>
        <span className="muted" style={{ fontSize: 12 }}>{label}</span>
        <input className="input" autoFocus value={v} onChange={(e) => setV(e.target.value)} onKeyDown={enter} />
        {err && v.trim() && <span className="field-err" role="alert">{err}</span>}
      </label>
      {folder && (
        <label style={{ display: 'grid', gap: 6, padding: '0 20px 16px' }}>
          <span className="muted" style={{ fontSize: 12 }}>{tr('Cartella (vuota = nessuna; una nuova si crea scrivendola)', 'Folder (empty = none; type a new name to create one)')}</span>
          <input className="input mono" list="prompt-folders" aria-label={tr('Cartella', 'Folder')} placeholder="shipments" spellCheck={false} value={f} onChange={(e) => setF(e.target.value)} onKeyDown={enter} />
          <datalist id="prompt-folders">{folder.options.map((o) => <option key={o} value={o} />)}</datalist>
          {folderErr && <span className="field-err" role="alert">{folderErr}</span>}
        </label>
      )}
    </Dialog>
  );
}

/** Calls `close` on a press outside `inside`, or when the window loses focus; returns the cleanup.
 * `pointerdown`, captured: the diagram and the panel handles stop `mousedown` before it gets here. */
function onAway(inside: () => (Node | null)[], close: () => void) {
  const away = (e: Event) => { if (!inside().some((n) => n?.contains(e.target as Node))) close(); };
  window.addEventListener('pointerdown', away, true);
  window.addEventListener('blur', close);
  return () => { window.removeEventListener('pointerdown', away, true); window.removeEventListener('blur', close); };
}

/** Small popover menu anchored to its trigger. */
export function Menu({ trigger, items, align = 'left', label }: {
  trigger: (open: () => void) => ReactNode; items: MenuItem[]; align?: 'left' | 'right'; label?: string;
}) {
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const off = onAway(() => [ref.current], () => setOpen(false));
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    window.addEventListener('keydown', key);
    return () => { off(); window.removeEventListener('keydown', key); };
  }, [open]);
  return (
    <div ref={ref} style={{ position: 'relative' }}>
      {trigger(() => setOpen((o) => !o))}
      {open && (
        <div className="menu" role="menu" aria-label={label} style={align === 'right' ? { right: 0 } : { left: 0 }} onKeyDown={menuKeys}>
          <MenuItems items={items} close={() => setOpen(false)} />
        </div>
      )}
    </div>
  );
}

export type MenuItem = { label: ReactNode; onClick: () => void; danger?: boolean; disabled?: boolean; checked?: boolean; title?: string } | { heading: string } | { sub: string; icon?: ReactNode; items: MenuItem[] } | 'sep';

/** The items of a menu. One with `sub` opens its own list in the same place, with a way back. */
function MenuItems({ items, close }: { items: MenuItem[]; close: () => void }) {
  const [sub, setSub] = useState<string>();
  const inside = items.find((it): it is Extract<MenuItem, { sub: string }> => it !== 'sep' && 'sub' in it && it.sub === sub);
  const back = useRef<HTMLButtonElement>(null);
  useEffect(() => { if (sub) back.current?.focus(); }, [sub]);
  return (
    <>
      {inside && <button ref={back} role="menuitem" className="menu-item menu-back" aria-label={tr(`Indietro da ${inside.sub}`, `Back from ${inside.sub}`)} onClick={() => setSub(undefined)}><ChevronLeft size={13} />{inside.sub}</button>}
      {(inside?.items ?? items).map((it, i) => it === 'sep' ? <div key={i} className="menu-sep" role="separator" /> : 'heading' in it ? <div key={i} className="menu-heading" role="presentation">{it.heading}</div>
        : 'sub' in it ? <button key={i} role="menuitem" aria-haspopup="menu" className="menu-item" onClick={() => setSub(it.sub)}>{it.icon}{it.sub}<ChevronRight size={13} className="faint" style={{ marginLeft: 'auto' }} /></button> : (
          <button key={i} role={it.checked === undefined ? 'menuitem' : 'menuitemradio'} aria-checked={it.checked} title={it.title}
            className={`menu-item${it.danger ? ' danger' : ''}`} disabled={it.disabled} onClick={() => { close(); it.onClick(); }}>
            {it.checked !== undefined && <span className="menu-check">{it.checked && <Check size={12} />}</span>}{it.label}
          </button>
        ))}
    </>
  );
}

/** Moves focus among the enabled items of a menu with the arrow keys, Home and End. */
function menuKeys(e: React.KeyboardEvent<HTMLElement>) {
  const items = [...e.currentTarget.querySelectorAll<HTMLButtonElement>('[role^=menuitem]:not(:disabled)')];
  const i = items.indexOf(document.activeElement as HTMLButtonElement);
  const go = { ArrowDown: i + 1, ArrowUp: i - 1, Home: 0, End: items.length - 1 }[e.key];
  if (go === undefined || !items.length) return;
  e.preventDefault();
  items[(go + items.length) % items.length].focus();
}

/** Menu opened at a point (right click, end of a drag). First enabled item focused: Enter picks it. */
export function ContextMenu({ x, y, items, onClose, label }: { x: number; y: number; items: MenuItem[]; onClose: () => void; label: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ x, y });
  useLayoutEffect(() => {
    // Kept inside the window.
    const r = ref.current!.getBoundingClientRect();
    setAt({ x: Math.max(4, Math.min(x, window.innerWidth - r.width - 4)), y: Math.max(4, Math.min(y, window.innerHeight - r.height - 4)) });
    ref.current!.querySelector<HTMLButtonElement>('[role^=menuitem]:not(:disabled)')?.focus();
  }, [x, y]);
  useEffect(() => {
    const off = onAway(() => [ref.current], onClose);
    const wheel = (e: Event) => { if (!ref.current?.contains(e.target as Node)) onClose(); };
    const key = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); onClose(); } else if (e.key === 'Tab') onClose(); };
    window.addEventListener('wheel', wheel, true);
    window.addEventListener('keydown', key, true);
    return () => {
      off(); window.removeEventListener('wheel', wheel, true); window.removeEventListener('keydown', key, true);
    };
  }, [onClose]);
  return createPortal(
    <div ref={ref} className="menu ctx-menu" role="menu" aria-label={label} style={{ left: at.x, top: at.y }} onKeyDown={menuKeys}
      onContextMenu={(e) => e.preventDefault()}>
      <MenuItems items={items} close={onClose} />
    </div>,
    document.body,
  );
}

/** Drop-down list in the app's style (native <select> popups cannot be styled). Select-only combobox, ARIA 1.2. */
export function Select<T extends string>({ value, options, onChange, label, className = 'select', style }: {
  value: T; options: { value: T; label: ReactNode }[]; onChange: (v: T) => void; label: string; className?: string; style?: CSSProperties;
}) {
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [at, setAt] = useState<{ left: number; top: number; minWidth: number }>();
  const btn = useRef<HTMLButtonElement>(null), list = useRef<HTMLDivElement>(null);
  const id = useId();
  const current = options.findIndex((o) => o.value === value);
  /** Below the button, or above it when there is no room. */
  const place = () => {
    const r = btn.current!.getBoundingClientRect();
    const room = Math.min(260, options.length * 28 + 10);
    const below = window.innerHeight - r.bottom > room;
    return { left: r.left, top: below ? r.bottom + 4 : Math.max(4, r.top - 4 - room), minWidth: r.width };
  };
  const show = (i = Math.max(0, current)) => {
    setAt(place());
    setActive(i);
    setOpen(true);
  };
  const pick = (i: number) => { setOpen(false); btn.current?.focus(); if (options[i] && options[i].value !== value) onChange(options[i].value); };
  useEffect(() => {
    if (!open) return;
    const off = onAway(() => [list.current, btn.current], () => setOpen(false));
    // The page or a panel scrolling (also the browser bringing the focused button into view) moves
    // the button: the list follows it, and closes only when the button is out of the window.
    const follow = (e: Event) => {
      if (list.current?.contains(e.target as Node) || !btn.current) return;
      const r = btn.current.getBoundingClientRect();
      if (r.bottom < 0 || r.top > window.innerHeight) setOpen(false);
      else setAt(place());
    };
    window.addEventListener('scroll', follow, true);
    window.addEventListener('resize', follow);
    return () => { off(); window.removeEventListener('scroll', follow, true); window.removeEventListener('resize', follow); };
    // `place` only reads the button and the number of options.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);
  useEffect(() => { if (open) list.current?.children[active]?.scrollIntoView({ block: 'nearest' }); }, [open, active]);
  const onKey = (e: React.KeyboardEvent) => {
    const n = options.length;
    if (!open) {
      if (['ArrowDown', 'ArrowUp', 'Enter', ' '].includes(e.key)) { e.preventDefault(); show(); }
      return;
    }
    const move: Record<string, number> = { ArrowDown: Math.min(n - 1, active + 1), ArrowUp: Math.max(0, active - 1), Home: 0, End: n - 1 };
    if (e.key in move) { e.preventDefault(); setActive(move[e.key]); }
    else if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); pick(active); }
    else if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); setOpen(false); }
    else if (e.key === 'Tab') setOpen(false);
    else if (e.key.length === 1) {
      // Type-ahead: next option starting with the letter.
      const k = e.key.toLowerCase();
      const text = (o: { value: T; label: ReactNode }) => (typeof o.label === 'string' ? o.label : o.value).toLowerCase();
      const j = [...options.keys()].map((d) => (active + 1 + d) % n).find((d) => text(options[d]).startsWith(k));
      if (j !== undefined) setActive(j);
    }
  };
  return (
    <>
      <button ref={btn} type="button" role="combobox" aria-label={label} aria-haspopup="listbox" aria-expanded={open} aria-controls={id}
        aria-activedescendant={open ? `${id}-${active}` : undefined} className={`${className} select-btn`} style={style}
        onClick={() => (open ? setOpen(false) : show())} onKeyDown={onKey}>
        <span className="select-v">{options[current]?.label ?? value}</span><ChevronDown size={12} className="faint" />
      </button>
      {open && at && createPortal(
        <div ref={list} id={id} role="listbox" aria-label={label} className="menu select-list" style={{ ...at, position: 'fixed' }}>
          {options.map((o, i) => (
            <div key={o.value} id={`${id}-${i}`} role="option" aria-selected={o.value === value} className={`menu-item${i === active ? ' active' : ''}`}
              onMouseEnter={() => setActive(i)} onMouseDown={(e) => e.preventDefault()} onClick={() => pick(i)}>
              <span className="menu-check">{o.value === value && <Check size={12} />}</span>{o.label}
            </div>
          ))}
        </div>,
        document.body,
      )}
    </>
  );
}

/** Covers the work area while a Project opens, is created or imported (shows after a short wait, so quick opens do not flash). */
export function Loading({ label }: { label: string }) {
  return (
    <div className="loading" role="status" aria-live="polite">
      <div className="loading-box">
        <span className="spinner" aria-hidden="true" />
        <span>{label}</span>
      </div>
    </div>
  );
}

/** Text input that commits on Enter/blur and reverts on Escape. Remounted (key) when the value changes outside. */
export function Field({ value, onCommit, className, label, placeholder, autoFocus, validate, list, style, onError, revertOnError }: {
  value: string; onCommit: (v: string) => Promise<string | undefined>; className: string; label: string; placeholder?: string;
  autoFocus?: boolean; validate?: (v: string) => string | undefined; list?: string; style?: CSSProperties;
  /** Report errors to the parent instead of showing them under the field (grid cells). */
  onError?: (e?: string) => void;
  /** Go back to the stored value when the commit fails (e.g. a cancelled rename). */
  revertOnError?: boolean;
}) {
  const [v, setV] = useState(value);
  const [err, setErr] = useState<string>();
  const commit = async () => {
    if (v === value) return setErr(undefined);
    const e = validate?.(v) ?? (await onCommit(v));
    if (e && revertOnError) setV(value);
    setErr(e);
    onError?.(e);
  };
  return (
    <>
      <input className={className} aria-label={label} aria-invalid={!!err} title={err} value={v} placeholder={placeholder} autoFocus={autoFocus}
        spellCheck={false} list={list} style={style} onFocus={(e) => autoFocus && e.target.select()}
        onChange={(e) => setV(e.target.value)} onBlur={commit}
        onKeyDown={(e) => {
          // Consumed here: a dialog opened by the commit must not receive this same Enter.
          if (e.key === 'Enter') { e.preventDefault(); e.currentTarget.blur(); }
          if (e.key === 'Escape') { setV(value); setErr(undefined); }
        }} />
      {err && !onError && <div className="field-err" role="alert">{err}</div>}
    </>
  );
}

/** A drag handle that resizes the panel next to it (mouse, touch, or arrow keys). `edge` is the
 * panel's edge the handle sits on: dragging away from the panel makes it bigger. */
export function Resizer({ edge, value, min, max, onChange, label, className = '' }: {
  edge: 'left' | 'right' | 'top' | 'bottom'; value: number; min: number; max: number; onChange: (v: number) => void; label: string; className?: string;
}) {
  const clamp = (v: number) => Math.round(Math.min(max, Math.max(min, v)));
  const vertical = edge === 'left' || edge === 'right';
  return (
    <div role="separator" aria-label={label} aria-orientation={vertical ? 'vertical' : 'horizontal'} aria-valuenow={value} aria-valuemin={min} aria-valuemax={max}
      tabIndex={0} className={`resizer ${vertical ? 'col' : 'row'} ${className}`}
      onPointerDown={(e) => {
        e.preventDefault();
        const start = vertical ? e.clientX : e.clientY, from = value, el = e.currentTarget;
        const sign = edge === 'right' || edge === 'bottom' ? 1 : -1;
        el.setPointerCapture(e.pointerId);
        const move = (m: PointerEvent) => onChange(clamp(from + sign * ((vertical ? m.clientX : m.clientY) - start)));
        const up = () => { el.removeEventListener('pointermove', move); el.removeEventListener('pointerup', up); el.removeEventListener('pointercancel', up); };
        el.addEventListener('pointermove', move);
        el.addEventListener('pointerup', up);
        el.addEventListener('pointercancel', up);
      }}
      onKeyDown={(e) => {
        const grow = { right: 'ArrowRight', left: 'ArrowLeft', top: 'ArrowUp', bottom: 'ArrowDown' }[edge];
        const shrink = { right: 'ArrowLeft', left: 'ArrowRight', top: 'ArrowDown', bottom: 'ArrowUp' }[edge];
        if (e.key === grow || e.key === shrink) { e.preventDefault(); onChange(clamp(value + (e.key === grow ? 16 : -16))); }
      }} />
  );
}

/** "Direzione → Oggetti → Importa": where the person is in the sync, at the top of its dialogs. */
export function Steps({ labels, current, route }: { labels: string[]; current: number; route?: ReactNode }) {
  return (
    <ol className="steps" aria-label={tr('Passi', 'Steps')}>
      {labels.map((l, i) => (
        <li key={l} className={i < current ? 'done' : i === current ? 'on' : ''} aria-current={i === current ? 'step' : undefined}>
          <span className="steps-n">{i < current ? '✓' : i + 1}</span>{l}
        </li>
      ))}
      {route && <li className="steps-route mono">{route}</li>}
    </ol>
  );
}
