import type { ProjectView, Table } from '../src/api/bindings';

const col = (name: string, data_type: string) => ({ name, data_type, not_null: false, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] });
export function bigView(n = Number(process.env.PERF_N ?? 500)): ProjectView {
  const tables: Table[] = [];
  for (let i = 0; i < n; i++) {
    const cols = [col('id', 'bigint'), ...Array.from({ length: 15 }, (_, j) => col(`column_${j}`, j % 3 ? 'text' : 'integer'))];
    const parent = i > 0 ? Math.floor(i / 3) : -1;
    tables.push({
      name: { schema: 'public', name: `table_${i}` }, columns: cols,
      constraints: [{ name: `table_${i}_pkey`, kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }],
      foreign_keys: parent >= 0 ? [{ name: `fk_${i}`, columns: ['column_0'], ref_table: { schema: 'public', name: `table_${parent}` }, ref_columns: ['id'], on_delete: 'NoAction', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] }] : [],
      indexes: [], comment: null, owner: null, annotations: [],
    });
  }
  return { root: '/tmp/big', name: 'big', tables, objects: [], diagrams: {}, issues: [], can_undo: false, can_redo: false };
}

