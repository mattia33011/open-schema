// Changes to review (SPEC §7.4): labels for the "Attività dell'agente" feed and the canvas badges.
import type { ReviewItem, Target } from '../api/bindings';
import { tr } from './lang';
import { shown } from './names';

const q = (n: { schema: string; name: string }) => `${n.schema}.${n.name}`;
const diagramName = (path: string) => path.replace(/^diagrams\//, '').replace(/\.yaml$/, '');

/** A table or an object, as it is shown. */
const name = (n: Parameters<typeof q>[0]) => shown(q(n));

/** What the change is about, e.g. `public.orders.coupon_code` or `Diagramma sales: public.orders`. */
export function targetLabel(t: Target): string {
  switch (t.kind) {
    case 'Table': return name(t.table);
    case 'Object': return `${t.object} ${name(t.name)}`;
    case 'Diagram': return tr('diagramma {0}', 'diagram {0}', diagramName(t.path));
    case 'Column': return `${name(t.table)}.${t.name}`;
    case 'Constraint': return tr('{0} vincolo {1}', '{0} constraint {1}', name(t.table), t.name);
    case 'ForeignKey': return `${name(t.table)} FK ${t.name}`;
    case 'Index': return tr('{0} indice {1}', '{0} index {1}', name(t.table), t.name);
    case 'Entity': return `${diagramName(t.path)}: ${shown(t.table)}`;
    case 'Area': return `${diagramName(t.path)}: area ${t.name}`;
    case 'Note': return tr('{0}: nota «{1}»', '{0}: note “{1}”', diagramName(t.path), t.text);
  }
}

export const CHANGE_LABEL = () => ({ Added: tr('aggiunta', 'added'), Modified: tr('modificata', 'changed'), Removed: tr('rimossa', 'removed') } as const);

/** `AI · claude-code`, `esterna`, or `—` for deletions (they carry no mark). */
export function originLabel(i: ReviewItem): string {
  const from = i.mark?.from;
  if (!from) return '—';
  if (from === 'esterna') return tr('esterna', 'external');
  return from.startsWith('mcp:') ? `AI · ${from.slice(4)}` : from;
}

/** `HH:MM` local time of the mark, empty when unknown. */
export function timeLabel(i: ReviewItem): string {
  const d = i.mark?.at ? new Date(i.mark.at) : null;
  return d && !Number.isNaN(d.getTime()) ? d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' }) : '';
}

/** Newest first; deletions (no time) last. */
export function byTime(items: ReviewItem[]): ReviewItem[] {
  return [...items].sort((a, b) => (b.mark?.at ?? '').localeCompare(a.mark?.at ?? ''));
}

/** The changes of one table, one diagram or one other object. */
export interface ReviewGroup { key: string; label: string; /** `schema.name`, when it is a table. */ table?: string; kind: 'new' | 'changed' | 'removed'; note: string; items: ReviewItem[] }

const count = (n: number) => `${n} ${n === 1 ? tr('modifica', 'change') : tr('modifiche', 'changes')}`;

/** Groups the changes by what they belong to, the most recently touched first. */
export function reviewGroups(items: ReviewItem[]): ReviewGroup[] {
  const out = new Map<string, ReviewGroup>();
  for (const i of byTime(items)) {
    const t = i.target;
    const table = 'table' in t && typeof t.table === 'object' ? q(t.table) : undefined;
    const label = table !== undefined ? shown(table) : ('path' in t ? tr('diagramma {0}', 'diagram {0}', diagramName(t.path)) : targetLabel(t));
    const key = `${table ? 'table' : 'other'}:${label}`;
    const g = out.get(key) ?? { key, label, table, kind: 'changed', note: '', items: [] };
    g.items.push(i);
    // The whole thing appeared or went away, not just a part of it.
    if (['Table', 'Object', 'Diagram'].includes(t.kind) && i.change !== 'Modified') g.kind = i.change === 'Added' ? 'new' : 'removed';
    out.set(key, g);
  }
  for (const g of out.values()) g.note = g.kind === 'changed' ? count(g.items.length) : g.table ? { new: tr('tabella nuova', 'new table'), removed: tr('tabella eliminata', 'deleted table') }[g.kind] : { new: tr('nuovo', 'new'), removed: tr('eliminato', 'deleted') }[g.kind];
  return [...out.values()];
}

/** What a change is about, inside its group: the table or diagram is already named. */
export function itemLabel(t: Target): string {
  switch (t.kind) {
    case 'Column': return tr('colonna {0}', 'column {0}', t.name);
    case 'Constraint': return tr('vincolo {0}', 'constraint {0}', t.name);
    case 'ForeignKey': return tr('relazione {0}', 'relationship {0}', t.name);
    case 'Index': return tr('indice {0}', 'index {0}', t.name);
    case 'Entity': return tr('tabella {0}', 'table {0}', t.table);
    case 'Area': return `area ${t.name}`;
    case 'Note': return tr('nota «{0}»', 'note “{0}”', t.text);
    default: return targetLabel(t);
  }
}

/** How a changed table is marked on the diagram: a label above it, and its touched columns. */
export interface Mark { kind: 'new' | 'changed'; label: string; cols: Set<string> }
export function reviewMarks(groups: ReviewGroup[]): Map<string, Mark> {
  const out = new Map<string, Mark>();
  for (const g of groups) {
    if (!g.table || g.kind === 'removed') continue;
    out.set(g.table, { kind: g.kind, label: g.kind === 'new' ? tr('Nuova', 'New') : g.note, cols: new Set(g.items.flatMap(({ target: t }) => (t.kind === 'Column' ? [t.name] : []))) });
  }
  return out;
}

/** The origins present, as labelled, in a stable order (agents first, then `esterna`, then `—`). */
export function origins(items: ReviewItem[]): string[] {
  const rank = (o: string) => (o.startsWith('AI') ? 0 : o === '—' ? 2 : 1);
  return [...new Set(items.map(originLabel))].sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
}
