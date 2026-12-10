import { useState } from 'react';
import { Bot, Check, ChevronDown, ChevronRight, Undo2 } from 'lucide-react';
import type { ReviewItem, Target } from '../api/bindings';
import { byTime, CHANGE_LABEL, originLabel, origins, targetLabel, timeLabel } from '../lib/review';

/** "Attività dell'agente" (SPEC §7.4): Changes made outside the UI, newest first, each with its diff,
 * Rifiuta (Ripristina for deletions) and Accetta. Shown only while there is something to review. */
export function ReviewFeed({ items, onAccept, onReject, title = "Attività dell'agente" }: {
  items: ReviewItem[];
  /** Without both, the list is read-only (a comparison with a commit). */
  onAccept?: (targets: Target[]) => void;
  onReject?: (targets: Target[]) => void;
  title?: string;
}) {
  const [open, setOpen] = useState<string>();
  const [only, setOnly] = useState<string>();
  const all = origins(items);
  // A filter on an origin that is no longer in the list shows everything again.
  const from = only && all.includes(only) ? only : undefined;
  const sorted = byTime(items).filter((i) => !from || originLabel(i) === from);
  return (
    <section className="feed" aria-label={title}>
      <div className="feed-h">
        <Bot size={14} />
        <b>{title}</b>
        <span className="count">{items.length}</span>
        <span className="spacer" />
        {onReject && <button className="btn sm" onClick={() => onReject(sorted.map((i) => i.target))} title="Torna allo Stato accettato"><Undo2 size={13} />Rifiuta tutto</button>}
        {onAccept && <button className="btn sm" onClick={() => onAccept(sorted.map((i) => i.target))}><Check size={13} />Accetta tutto</button>}
      </div>
      {all.length > 1 && (
        <div className="feed-filter seg" role="tablist" aria-label="Origine">
          {[undefined, ...all].map((o) => (
            <button key={o ?? ''} role="tab" aria-selected={from === o} className={from === o ? 'on' : ''} onClick={() => setOnly(o)}>{o ?? 'Tutte'}</button>
          ))}
        </div>
      )}
      <ul className="feed-list">
        {sorted.map((i) => {
          const key = JSON.stringify(i.target);
          const shown = open === key;
          const label = targetLabel(i.target);
          return (
            <li key={key} className={`feed-item ${i.change.toLowerCase()}`}>
              <div className="feed-row">
                <button className="icon-btn sm" aria-expanded={shown} aria-label={`Differenze di ${label}`} onClick={() => setOpen(shown ? undefined : key)}>
                  {shown ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                </button>
                <div className="feed-main">
                  <div className="mono feed-obj" title={label}>{label}</div>
                  <div className="faint feed-meta">
                    {timeLabel(i) && <span>{timeLabel(i)}</span>}
                    <span className={i.mark?.from.startsWith('mcp:') ? 'origin ai' : 'origin'}>{originLabel(i)}</span>
                    <span className={`tag ${i.change.toLowerCase()}`}>{CHANGE_LABEL[i.change]}</span>
                  </div>
                </div>
                {onReject && <button className="btn sm" onClick={() => onReject([i.target])} title="Torna allo Stato accettato">
                  <Undo2 size={13} />{i.change === 'Removed' ? 'Ripristina' : 'Rifiuta'}
                </button>}
                {onAccept && <button className="btn sm primary" onClick={() => onAccept([i.target])}><Check size={13} />Accetta</button>}
              </div>
              {shown && (
                <div className="feed-diff mono">
                  {i.before !== null && <pre className="del" aria-label="Prima">{i.before}</pre>}
                  {i.after !== null && <pre className="add" aria-label="Dopo">{i.after}</pre>}
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
