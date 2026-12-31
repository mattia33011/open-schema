// The pictures of the app on the site: the real interface with sample data, in both languages.
// Start the app's page first (npm run dev -- --port 5181 in app/), then: node site/shots.mjs
import { chromium } from '../app/node_modules/@playwright/test/index.mjs';

const col = (name, data_type, not_null = false, more = {}) => ({ name, data_type, not_null, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [], ...more });
const id = () => col('id', 'bigint', true);
const table = (schema, name, columns, fks = [], comment = null) => ({
  name: { schema, name }, columns, comment, owner: null, annotations: [],
  constraints: [{ name: `${name}_pkey`, kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }],
  foreign_keys: fks.map(([column, s, t]) => ({ name: `${name}_${column}_fkey`, columns: [column], ref_table: { schema: s, name: t }, ref_columns: ['id'], on_delete: 'NoAction', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] })),
  indexes: fks.map(([column]) => ({ name: `${name}_${column}_idx`, unique: false, columns: [column], definition: `CREATE INDEX ${name}_${column}_idx ON ${schema}.${name} (${column})`, annotations: [] })),
});
const tables = [
  table('public', 'customer', [id(), col('email', 'text', true), col('full_name', 'text'), col('created_at', 'timestamptz', true)]),
  table('public', 'address', [id(), col('customer_id', 'bigint', true), col('city', 'text', true), col('postcode', 'text')], [['customer_id', 'public', 'customer']]),
  table('store', 'orders', [id(), col('customer_id', 'bigint', true), col('status', 'store.order_status', true), col('total', 'numeric(12,2)', true), col('paid_at', 'timestamptz')], [['customer_id', 'public', 'customer']]),
  table('store', 'order_item', [id(), col('order_id', 'bigint', true), col('product_id', 'bigint', true), col('qty', 'integer', true)], [['order_id', 'store', 'orders'], ['product_id', 'store', 'product']]),
  table('store', 'product', [id(), col('sku', 'text', true), col('name', 'text', true), col('price', 'numeric(12,2)', true)]),
  table('store', 'refund', [id(), col('order_id', 'bigint', true), col('amount', 'numeric(12,2)', true), col('reason', 'text')], [['order_id', 'store', 'orders']]),
];
const at = [['public.customer', 0, 0], ['public.address', 0, 250], ['store.orders', 330, 40], ['store.refund', 690, 0], ['store.order_item', 330, 300], ['store.product', 690, 270]];
const mark = { from: 'mcp:claude-code', at: '2026-12-20T10:00:00Z' };
const view = {
  root: '/home/ada/shop', name: 'shop', tables, objects: [{ kind: 'type', name: { schema: 'store', name: 'order_status' }, file: 'schema/store/types/order_status.sql' }],
  diagrams: { 'diagrams/orders.yaml': { diagram: 'Orders', show: 'columns', entities: at.map(([ref, x, y]) => ({ ref, x, y, color: null, columns: null })), areas: [], notes: [] } },
  issues: [], can_undo: false, can_redo: false,
  review: [
    { target: { kind: 'Column', table: { schema: 'store', name: 'orders' }, column: 'paid_at' }, change: 'Added', mark, before: null, after: 'paid_at timestamptz' },
    { target: { kind: 'Table', table: { schema: 'store', name: 'refund' } }, change: 'Added', mark, before: null, after: 'CREATE TABLE store.refund (…);' },
  ],
};
const state = {
  view, calls: [],
  ds: { datasources: [{ id: 'dev', name: 'Shop dev', dialect: 'postgres', host: 'localhost', port: 5432, database: 'shop_dev', user: 'dev', ssl: 'prefer' }], environments: [{ name: 'dev', color: '#4FC48D', protected: false, datasource: 'dev' }], protected: {}, baselines: {}, path: '/home/ada/.config/open-schema/datasources.yaml' },
  git: { info: { installed: true, repo: true, user_name: 'Ada', user_email: 'ada@example.com', configured: true, branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0, remotes: ['origin'], changed: ['schema/store/orders.sql'], conflicts: [], merging: false, stash: false } },
};

const browser = await chromium.launch();
await Promise.all([['en', 'en-US', /Open Project/], ['it', 'it-IT', /Apri Progetto/]].map(async ([lang, locale, open]) => {
  const page = await browser.newPage({ viewport: { width: 1440, height: 860 }, deviceScaleFactor: 2, locale, reducedMotion: 'reduce', colorScheme: 'dark' });
  page.on('pageerror', (e) => { throw e; });
  // The app starts in English until a language is chosen.
  await page.addInitScript(([s, l]) => { window.__OPEN_SCHEMA_E2E__ = s; localStorage.setItem('lang', l); }, [state, lang]);
  await page.goto('http://localhost:5181/');
  await page.getByRole('button', { name: open }).click();
  await page.getByRole('button', { name: 'Orders', exact: true }).first().click();
  await page.locator('.tnode').nth(5).waitFor();
  await page.waitForTimeout(800);
  const file = (name) => new URL(`${name}-${lang}.png`, import.meta.url).pathname;
  await page.screenshot({ path: file('app') });
  await page.screenshot({ path: file('phone'), clip: { x: 420, y: 285, width: 400, height: 490 } });
}));
await browser.close();
