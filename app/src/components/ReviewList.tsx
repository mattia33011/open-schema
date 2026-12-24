import { useState } from 'react';
import { ChevronDown, ChevronLeft, ChevronRight } from 'lucide-react';
import type { ReviewItem, Target } from '../api/bindings';
import { LineDiff } from './LineDiff';
import { CHANGE_LABEL, itemLabel, originLabel, origins, reviewGroups, timeLabel, type ReviewGroup } from '../lib/review';

const SIGN = { new: '+', changed: '~', removed: '−' } as const;
const undoLabel = (g: ReviewGroup) => (g.kind === 'removed' ? 'Ripristina' : 'Rifiuta');
const targets = (g: ReviewGroup) => g.items.map((i) => i.target);

/** The changes made outside the UI (SPEC §7.4), one line per table or diagram: open it to read them, accept or reject. */
export function ReviewList({ items, open, onOpen, onAccept, onReject }: {
  items: ReviewItem[]; open?: string; onOpen: (key?: string) => void; onAccept: (t: Target[]) => void; onReject: (t: Target[]) => void;
}) {
  const [only, setOnly] = useState<string>();
  const all = origins(items);
  // A filter on an origin that is no longer in the list shows everything again.
  const from = only && all.includes(only) ? only : undefined;
  const shown = items.filter((i) => !from || originLabel(i) === from);
  return (
    <section className="rev" aria-label="Modifiche da rivedere">
      <div className="rev-h">
        <b>{shown.length} {shown.length === 1 ? 'modifica' : 'modifiche'} da rivedere</b><span className="spacer" />
        <button className="link muted" title="Torna allo Stato accettato" onClick={() => onReject(shown.map((i) => i.target))}>Rifiuta tutte</button>
        <button className="link" onClick={() => onAccept(shown.map((i) => i.target))}>Accetta tutte</button>
      </div>
      {all.length > 1 && (
        <div className="seg rev-filter" role="tablist" aria-label="Origine">
          {[undefined, ...all].map((o) => <button key={o ?? ''} role="tab" aria-selected={from === o} className={from === o ? 'on' : ''} onClick={() => setOnly(o)}>{o ?? 'Tutte'}</button>)}
        </div>
      )}
      <ul className="rev-list">
        {reviewGroups(shown).map((g) => {
          const on = g.key === open;
          return (
            <li key={g.key} className={`rev-g ${g.kind}${on ? ' on' : ''}`}>
              <button className="rev-t" aria-expanded={on} aria-label={`Differenze di ${g.label}`} onClick={() => onOpen(on ? undefined : g.key)}>
                <span className="rev-s" aria-hidden>{SIGN[g.kind]}</span><span className="mono rev-n">{g.label}</span><span className="muted">{g.note}</span>{on ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
              </button>
              {on && (
                <div className="rev-b">
                  {g.items.map((i) => (
                    <div key={JSON.stringify(i.target)}>
                      {g.items.length > 1 && (
                        <div className="rev-i">
                          <span className="mono" title={`${timeLabel(i)} ${originLabel(i)}`}>{itemLabel(i.target)} <span className="faint">{CHANGE_LABEL[i.change]}</span></span>
                          <span className="spacer" />
                          <button className="link muted" aria-label={`Rifiuta ${itemLabel(i.target)}`} onClick={() => onReject([i.target])}>Rifiuta</button>
                          <button className="link" aria-label={`Accetta ${itemLabel(i.target)}`} onClick={() => onAccept([i.target])}>Accetta</button>
                        </div>
                      )}
                      <LineDiff before={i.before} after={i.after} />
                    </div>
                  ))}
                  <div className="rev-f">
                    <span className="faint">{timeLabel(g.items[0])} <span className={g.items.some((i) => i.mark?.from.startsWith('mcp:')) ? 'origin ai' : 'origin'}>{origins(g.items).join(', ')}</span></span>
                    <span className="spacer" />
                    <button className="btn sm" title="Torna allo Stato accettato" onClick={() => onReject(targets(g))}>{undoLabel(g)}</button>
                    <button className="btn sm primary" onClick={() => onAccept(targets(g))}>Accetta</button>
                  </div>
                </div>
              )}
            </li>
          );
        })}
      </ul>
    </section>
  );
}

/** On the diagram: goes through the changed tables one at a time. */
export function ReviewBar({ groups, at, onGo, onAccept, onReject }: { groups: ReviewGroup[]; at?: string; onGo: (g: ReviewGroup) => void; onAccept: (g: ReviewGroup) => void; onReject: (g: ReviewGroup) => void }) {
  const found = groups.findIndex((g) => g.key === at), i = Math.max(0, found), g = groups[i], n = groups.length;
  return (
    <div className="rev-bar" role="group" aria-label="Revisione sul diagramma">
      {n > 1 && <button className="icon-btn sm" aria-label="Modifica precedente" onClick={() => onGo(groups[(i + n - 1) % n])}><ChevronLeft size={15} /></button>}
      <button className="rev-at" title="Mostra nel diagramma" onClick={() => onGo(g)}><span className="mono">{g.label}</span><span className="muted">{n > 1 ? `${i + 1} di ${n}` : g.note}</span></button>
      {/* The first press shows the table on screen, the next ones go on. */}
      {n > 1 && <button className="icon-btn sm" aria-label="Modifica successiva" onClick={() => onGo(groups[found < 0 ? 0 : (i + 1) % n])}><ChevronRight size={15} /></button>}
      <button className="btn sm" title="Torna allo Stato accettato" onClick={() => onReject(g)}>{undoLabel(g)}</button>
      <button className="btn sm primary" onClick={() => onAccept(g)}>Accetta</button>
    </div>
  );
}
