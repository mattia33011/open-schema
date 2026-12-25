import { useState } from 'react';
import { ChevronDown, ChevronRight, GitCompareArrows } from 'lucide-react';
import type { ReviewItem } from '../api/bindings';
import { LineDiff } from './LineDiff';
import { byTime, CHANGE_LABEL, originLabel, origins, targetLabel, timeLabel } from '../lib/review';
import { tr } from '../lib/lang';

/** The differences with a commit, read-only, each with its diff. */
export function ReviewFeed({ items, title }: { items: ReviewItem[]; title: string }) {
  const [open, setOpen] = useState<string>();
  const [only, setOnly] = useState<string>();
  const all = origins(items);
  // A filter on an origin that is no longer in the list shows everything again.
  const from = only && all.includes(only) ? only : undefined;
  const sorted = byTime(items).filter((i) => !from || originLabel(i) === from);
  return (
    <section className="feed" aria-label={title}>
      <div className="feed-h">
        <GitCompareArrows size={14} />
        <b>{title}</b>
        <span className="count">{items.length}</span>
      </div>
      {all.length > 1 && (
        <div className="feed-filter seg" role="tablist" aria-label={tr('Origine', 'Origin')}>
          {[undefined, ...all].map((o) => (
            <button key={o ?? ''} role="tab" aria-selected={from === o} className={from === o ? 'on' : ''} onClick={() => setOnly(o)}>{o ?? tr('Tutte', 'All')}</button>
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
                <button className="icon-btn sm" aria-expanded={shown} aria-label={tr(`Differenze di ${label}`, `Differences in ${label}`)} onClick={() => setOpen(shown ? undefined : key)}>
                  {shown ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                </button>
                <div className="feed-main">
                  <div className="mono feed-obj" title={label}>{label}</div>
                  <div className="faint feed-meta">
                    {timeLabel(i) && <span>{timeLabel(i)}</span>}
                    <span className={i.mark?.from.startsWith('mcp:') ? 'origin ai' : 'origin'}>{originLabel(i)}</span>
                    <span className={`tag ${i.change.toLowerCase()}`}>{CHANGE_LABEL()[i.change]}</span>
                  </div>
                </div>
              </div>
              {shown && (
                <LineDiff before={i.before} after={i.after} />
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
