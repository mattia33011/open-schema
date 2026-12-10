// Changes to review (SPEC §7.4): labels for the "Attività dell'agente" feed and the canvas badges.
import type { ReviewItem, Target } from '../api/bindings';

const q = (n: { schema: string; name: string }) => `${n.schema}.${n.name}`;
const diagramName = (path: string) => path.replace(/^diagrams\//, '').replace(/\.yaml$/, '');

/** What the change is about, e.g. `public.orders.coupon_code` or `Diagramma sales: public.orders`. */
export function targetLabel(t: Target): string {
  switch (t.kind) {
    case 'Table': return q(t.table);
    case 'Object': return `${t.object} ${q(t.name)}`;
    case 'Diagram': return `diagramma ${diagramName(t.path)}`;
    case 'Column': return `${q(t.table)}.${t.name}`;
    case 'Constraint': return `${q(t.table)} vincolo ${t.name}`;
    case 'ForeignKey': return `${q(t.table)} FK ${t.name}`;
    case 'Index': return `${q(t.table)} indice ${t.name}`;
    case 'Entity': return `${diagramName(t.path)}: ${t.table}`;
    case 'Area': return `${diagramName(t.path)}: area ${t.name}`;
    case 'Note': return `${diagramName(t.path)}: nota «${t.text}»`;
  }
}

export const CHANGE_LABEL = { Added: 'aggiunta', Modified: 'modificata', Removed: 'rimossa' } as const;

/** `AI · claude-code`, `esterna`, or `—` for deletions (they carry no mark). */
export function originLabel(i: ReviewItem): string {
  const from = i.mark?.from;
  if (!from) return '—';
  return from.startsWith('mcp:') ? `AI · ${from.slice(4)}` : from;
}

/** `HH:MM` local time of the mark, empty when unknown. */
export function timeLabel(i: ReviewItem): string {
  const d = i.mark?.at ? new Date(i.mark.at) : null;
  return d && !Number.isNaN(d.getTime()) ? d.toLocaleTimeString('it-IT', { hour: '2-digit', minute: '2-digit' }) : '';
}

/** Newest first; deletions (no time) last. */
export function byTime(items: ReviewItem[]): ReviewItem[] {
  return [...items].sort((a, b) => (b.mark?.at ?? '').localeCompare(a.mark?.at ?? ''));
}

/** Tables (`schema.name`) with something to review, for the canvas badge. */
export function tablesToReview(items: ReviewItem[]): Set<string> {
  const out = new Set<string>();
  for (const { target: t } of items) if ('table' in t && typeof t.table === 'object') out.add(q(t.table));
  return out;
}

/** The origins present, as labelled, in a stable order (agents first, then `esterna`, then `—`). */
export function origins(items: ReviewItem[]): string[] {
  const rank = (o: string) => (o.startsWith('AI') ? 0 : o === '—' ? 2 : 1);
  return [...new Set(items.map(originLabel))].sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}
