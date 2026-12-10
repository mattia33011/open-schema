import { describe, expect, it } from 'vitest';
import type { Table } from '../api/bindings';
import { coverage, docIndex, linked, percent, relations, undocumented } from './docs';
import { column } from './model';

const fk = (name: string, cols: string[], to: string) => ({ name, columns: cols, ref_table: { schema: 'public', name: to }, ref_columns: ['id'], on_delete: 'Cascade' as const, on_update: 'NoAction' as const, match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] });
const t = (name: string, comment: string | null, cols: [string, string | null][], fks: ReturnType<typeof fk>[] = []): Table => ({
  name: { schema: 'public', name }, columns: cols.map(([c, cm]) => column(c, 'bigint', { comment: cm })), constraints: [], foreign_keys: fks, indexes: [], comment, owner: null, annotations: [],
});

describe('docs', () => {
  const a = t('customer', 'Clienti', [['id', 'Chiave'], ['email', ' ']]);
  const b = t('orders', null, [['id', null], ['customer_id', 'Cliente']], [fk('o_c', ['customer_id'], 'customer'), fk('o_self', ['id'], 'orders')]);
  const c = t('notes', 'Note', [['id', 'x']]);
  it('measures coverage', () => {
    expect(coverage([a, b, c])).toEqual({ tables: [2, 3], columns: [3, 5] });
    expect(percent([2, 3])).toBe(67);
    expect(percent([0, 0])).toBe(100);
  });
  it('flags tables missing a table or column comment', () => {
    expect([a, b, c].map(undocumented)).toEqual([true, true, false]);
  });
  it('filters the index by name, column and documentation', () => {
    expect(docIndex([a, b, c], 'EMAIL', false).map((x) => x.name.name)).toEqual(['customer']);
    expect(docIndex([a, b, c], '', true).map((x) => x.name.name)).toEqual(['customer', 'orders']);
    expect(docIndex([a, b, c], 'ord', false).map((x) => x.name.name)).toEqual(['orders']);
  });
  it('lists relations both ways and the linked tables', () => {
    expect(relations([a, b, c], 'public.customer')).toEqual([{ dir: 'in', table: 'public.orders', columns: ['customer_id'], refColumns: ['id'], name: 'o_c', onDelete: 'Cascade' }]);
    expect(relations([a, b, c], 'public.orders').map((r) => [r.dir, r.table])).toEqual([['out', 'public.customer'], ['out', 'public.orders'], ['in', 'public.orders']]);
    expect(linked([a, b, c], 'public.orders')).toEqual(['public.customer']);
    expect(relations([a, b, c], 'public.nope')).toEqual([]);
  });
});
