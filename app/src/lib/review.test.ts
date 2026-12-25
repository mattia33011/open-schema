import { describe, expect, it } from 'vitest';
import type { ReviewItem, Target } from '../api/bindings';
import { byTime, CHANGE_LABEL, itemLabel, originLabel, origins, reviewGroups, reviewMarks, targetLabel, timeLabel } from './review';

const t = { schema: 'public', name: 'orders' };
const item = (target: Target, from?: string, at?: string): ReviewItem => ({ target, change: 'Added', mark: from ? { from, at: at ?? '' } : null, before: null, after: null });

describe('review labels', () => {
  it('names every kind of target', () => {
    const p = 'diagrams/sales.yaml';
    expect([
      targetLabel({ kind: 'Table', table: t }),
      targetLabel({ kind: 'Object', object: 'view', name: t }),
      targetLabel({ kind: 'Diagram', path: p }),
      targetLabel({ kind: 'Column', table: t, name: 'id' }),
      targetLabel({ kind: 'Constraint', table: t, name: 'c' }),
      targetLabel({ kind: 'ForeignKey', table: t, name: 'f' }),
      targetLabel({ kind: 'Index', table: t, name: 'i' }),
      targetLabel({ kind: 'Entity', path: p, table: 'public.orders' }),
      targetLabel({ kind: 'Area', path: p, name: 'A' }),
      targetLabel({ kind: 'Note', path: p, text: 'hi', x: 0, y: 0 }),
    ]).toEqual([
      'public.orders', 'view public.orders', 'diagramma sales', 'public.orders.id', 'public.orders vincolo c',
      'public.orders FK f', 'public.orders indice i', 'sales: public.orders', 'sales: area A', 'sales: nota «hi»',
    ]);
    expect(CHANGE_LABEL().Removed).toBe('rimossa');
  });

  it('shows origin and time', () => {
    expect(originLabel(item({ kind: 'Table', table: t }, 'mcp:claude-code'))).toBe('AI · claude-code');
    expect(originLabel(item({ kind: 'Table', table: t }, 'esterna'))).toBe('esterna');
    expect(originLabel(item({ kind: 'Table', table: t }))).toBe('—');
    expect(originLabel(item({ kind: 'Table', table: t }, 'altro'))).toBe('altro');
    expect(timeLabel(item({ kind: 'Table', table: t }, 'esterna', '2026-11-14T10:05:00Z'))).toMatch(/^\d\d:05$/);
    expect(timeLabel(item({ kind: 'Table', table: t }, 'esterna', 'nope'))).toBe('');
    expect(timeLabel(item({ kind: 'Table', table: t }))).toBe('');
  });

  it('sorts newest first', () => {
    const a = item({ kind: 'Column', table: t, name: 'a' }, 'esterna', '2026-11-14T10:00:00Z');
    const b = item({ kind: 'Table', table: { schema: 's', name: 'x' } }, 'esterna', '2026-11-14T11:00:00Z');
    const c = item({ kind: 'Entity', path: 'diagrams/main.yaml', table: 'public.y' });
    expect(byTime([a, c, b])).toEqual([b, a, c]);
  });
});

describe('origins', () => {
  it('lists agents first, once each', () => {
    const it = (from?: string) => item({ kind: 'Table', table: t }, from, '');
    expect(origins([it('esterna'), it(), it('mcp:zed'), it('mcp:claude'), it('mcp:zed')])).toEqual(['AI · claude', 'AI · zed', 'esterna', '—']);
  });
});

describe('review groups', () => {
  const p = 'diagrams/sales.yaml';
  const ch = (target: Target, change: ReviewItem['change'], at = ''): ReviewItem => ({ target, change, mark: { from: 'mcp:x', at }, before: null, after: null });
  const groups = reviewGroups([
    ch({ kind: 'Column', table: t, name: 'coupon_id' }, 'Added', '2'),
    ch({ kind: 'Index', table: t, name: 'i' }, 'Added', '1'),
    ch({ kind: 'Table', table: { schema: 's', name: 'new' } }, 'Added', '3'),
    ch({ kind: 'Table', table: { schema: 's', name: 'old' } }, 'Removed'),
    ch({ kind: 'Entity', path: p, table: 's.new' }, 'Added'),
    ch({ kind: 'Diagram', path: 'diagrams/x.yaml' }, 'Added'),
    ch({ kind: 'Object', object: 'view', name: t }, 'Removed'),
  ]);

  it('puts the changes of a table together, newest first, and says what happened', () => {
    expect(groups.map((g) => [g.label, g.kind, g.note])).toEqual([
      ['s.new', 'new', 'tabella nuova'], ['public.orders', 'changed', '2 modifiche'], ['s.old', 'removed', 'tabella eliminata'],
      ['diagramma sales', 'changed', '1 modifica'], ['diagramma x', 'new', 'nuovo'], ['view public.orders', 'removed', 'eliminato'],
    ]);
  });

  it('marks on the diagram the tables that are still there', () => {
    const m = reviewMarks(groups);
    expect([...m].map(([k, v]) => [k, v.label, [...v.cols]])).toEqual([['s.new', 'Nuova', []], ['public.orders', '2 modifiche', ['coupon_id']]]);
  });

  it('names a change without repeating its table', () => {
    expect([
      itemLabel({ kind: 'Column', table: t, name: 'a' }), itemLabel({ kind: 'Constraint', table: t, name: 'a' }), itemLabel({ kind: 'ForeignKey', table: t, name: 'a' }),
      itemLabel({ kind: 'Index', table: t, name: 'a' }), itemLabel({ kind: 'Entity', path: p, table: 's.a' }), itemLabel({ kind: 'Area', path: p, name: 'a' }),
      itemLabel({ kind: 'Note', path: p, text: 'a', x: 0, y: 0 }), itemLabel({ kind: 'Table', table: t }),
    ]).toEqual(['colonna a', 'vincolo a', 'relazione a', 'indice a', 'tabella s.a', 'area a', 'nota «a»', 'public.orders']);
  });
});
