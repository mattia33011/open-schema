import { expect, test, type Page } from '@playwright/test';
import type { CompareChange, ProjectView, ReviewItem, Table } from '../src/api/bindings';

// The interface in English: the language of the system decides, the choice in the app wins and stays.
test.use({ locale: 'en-US' });

const col = (name: string, data_type: string, not_null = false) => ({ name, data_type, not_null, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] });
const table = (name: string, columns: Table['columns']): Table => ({
  name: { schema: 'shop', name }, columns,
  constraints: [{ name: `${name}_pkey`, kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }],
  foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [],
});
const customer = table('customer', [col('id', 'bigint', true), col('email', 'text', true)]);
const orders: Table = {
  ...table('orders', [col('id', 'bigint', true), col('customer_id', 'bigint'), col('paid_at', 'timestamptz')]),
  foreign_keys: [{ name: 'orders_customer_id_fkey', columns: ['customer_id'], ref_table: customer.name, ref_columns: ['id'], on_delete: 'Cascade', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] }],
  indexes: [{ name: 'orders_customer_idx', unique: false, columns: ['customer_id'], definition: 'CREATE INDEX orders_customer_idx ON shop.orders (customer_id)', annotations: [] }],
};
const review: ReviewItem[] = [
  { target: { kind: 'Column', table: orders.name, column: 'paid_at' } as ReviewItem['target'], change: 'Added', mark: { from: 'mcp:claude-code', at: '2026-11-14T10:00:00Z' }, before: null, after: 'paid_at timestamptz' },
  { target: { kind: 'Table', table: customer.name }, change: 'Added', mark: { from: 'esterna', at: '2026-11-14T10:05:00Z' }, before: null, after: 'CREATE TABLE shop.customer ();' },
];
const VIEW: ProjectView = { root: '/tmp/shop', name: 'shop', tables: [customer, orders], objects: [{ kind: 'view', name: { schema: 'shop', name: 'v_totals' }, file: 'schema/shop/views/v_totals.sql' }], diagrams: {}, issues: [{ severity: 'Warning', code: 'no-comment', message: 'Table without a comment', file: 'schema/shop/orders.sql', line: 1, object: 'shop.orders', fix: null }], can_undo: false, can_redo: false, review } as ProjectView;
const change = (id: string, name: string, side: CompareChange['side'], project: string | null, db: string | null): CompareChange => ({ id, key: { name: { schema: 'shop', name }, part: { kind: 'Table' } }, side, project, db, rename: null, blocked: null });
const STATE = {
  view: VIEW, calls: [],
  ds: { datasources: [{ id: 'dev', name: 'Shop dev', dialect: 'postgres', host: 'localhost', port: 5432, database: 'shop_dev', user: 'dev', ssl: 'prefer' }], environments: [{ name: 'dev', color: '#4FC48D', protected: false, datasource: 'dev' }], protected: {}, baselines: {}, path: '/home/u/datasources.yaml' },
  compare: { id: 'dev', name: 'Shop dev', env: 'dev', protected: false, read_only: false, database: 'shop_dev', version: '17.2', ms: 600, first: true, synced_at: null, ignored: 0, unnamed: 0, warnings: [], uncommitted: [], changes: [change('a', 'coupons', 'Db', null, 'CREATE TABLE shop.coupons (id bigint);'), change('b', 'gift_cards', 'Project', 'CREATE TABLE shop.gift_cards (id bigint);', null)] },
  steps: [{ sql: 'CREATE TABLE shop.gift_cards (id bigint);', item: 'b', destructive: false, note: null, transactional: true, impact: null }],
  git: { info: { installed: true, repo: true, user_name: 'Ada', user_email: 'ada@example.com', configured: true, branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0, remotes: ['origin'], changed: ['schema/shop/orders.sql'], conflicts: [], merging: false, stash: false } },
  agents: { agents: [{ id: 'claude', name: 'Claude Code', bin: 'claude', launch: 'claude', file: '.mcp.json', steps: 'Avvia il server.', steps_en: 'Start the server.', prompt_arg: '', found: true, linked: false }], command: null },
};

const ITALIAN = /[àèéìòù]|\b(il|lo|gli|di|del|della|dei|con|che|una|un|non|nessun\w*|sono|manca|senza|tabell[ae]|colonn[ae]|diagramm[ai]|progetto|ambient[ei]|cartell[ae]|chiudi|apri|salva|annulla|elimina|aggiungi|nuov[aoe]|righe|riga|nome|vincol[oi]|indic[ei]|esterna|accetta|rifiuta|cerca|errore|avviso|collega|importa|esporta|rinomina|altr[eio]|tutt[eio]|vuoto|lingua)\b/i;

/** Every text, label, tooltip and placeholder on screen that still reads as Italian. */
async function italian(page: Page): Promise<string[]> {
  const texts = await page.evaluate(() => {
    const out: string[] = [];
    const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    while (walk.nextNode()) if (!/^(SCRIPT|STYLE)$/.test(walk.currentNode.parentElement!.tagName)) out.push(walk.currentNode.textContent!.trim());
    for (const e of document.querySelectorAll('[aria-label],[title],[placeholder]')) for (const a of ['aria-label', 'title', 'placeholder']) out.push(e.getAttribute(a) ?? '');
    return [...new Set(out)];
  });
  return texts.filter((t) => t !== 'Italiano' && ITALIAN.test(t));
}

async function boot(page: Page) {
  await page.addInitScript((state) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = state; }, STATE);
  await page.goto('/');
}
const languages = (page: Page) => page.evaluate(() => (window as unknown as { __OPEN_SCHEMA_E2E__: { calls: { cmd: string; args: { lang?: string } }[] } }).__OPEN_SCHEMA_E2E__.calls.filter((c) => c.cmd === 'set_language').map((c) => c.args.lang));
const more = (page: Page) => page.locator('.topbar').getByRole('button', { name: 'More actions' }).click();

test('no Italian text is left in the English interface', async ({ page }) => {
  await boot(page);
  await expect(page.getByRole('button', { name: /Open Project/ })).toBeVisible();
  expect(await italian(page), 'start screen').toEqual([]);
  expect(await languages(page)).toEqual(['en']);
  await page.getByRole('button', { name: /Open Project/ }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  expect(await italian(page), 'diagram and review').toEqual([]);

  await more(page);
  expect(await italian(page), 'menu').toEqual([]);
  const entries = await page.getByRole('menuitem').allTextContents();
  await page.keyboard.press('Escape');
  for (const name of entries.filter((e) => /…$/.test(e.trim()))) {
    await more(page);
    await page.getByRole('menuitem', { name, exact: true }).click();
    await page.waitForTimeout(150);
    expect(await italian(page), name).toEqual([]);
    await page.keyboard.press('Escape');
    await page.keyboard.press('Escape');
  }
});

test('no Italian text is left in the English table inspector and synchronization', async ({ page }) => {
  await boot(page);
  await page.getByRole('button', { name: /Open Project/ }).click();
  await page.locator('.tnode').filter({ hasText: 'paid_at' }).getByText('orders', { exact: true }).click();
  for (const name of ['Constraints', 'Indexes', 'Annotations', 'Used by']) await page.locator('.inspector').getByRole('button', { name: new RegExp(`^${name}`) }).first().click();
  await expect(page.getByText('orders_pkey').first()).toBeVisible();
  expect(await italian(page), 'inspector').toEqual([]);
  await page.keyboard.press('Escape');

  await page.getByRole('button', { name: 'Synchronize', exact: true }).click();
  expect(await italian(page), 'synchronize').toEqual([]);
});

test('the language is chosen in the app, and remembered', async ({ page }) => {
  await boot(page);
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  await page.getByRole('button', { name: 'Italiano' }).click();
  await expect(page.getByRole('button', { name: /Apri Progetto/ })).toBeVisible();
  await expect(page.locator('html')).toHaveAttribute('lang', 'it');
  await page.reload();
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  await page.locator('.topbar').getByRole('button', { name: 'Altre azioni' }).click();
  await page.getByRole('menuitem', { name: 'Lingua' }).click();
  await page.getByRole('menuitemradio', { name: 'English' }).click();
  await expect(page.getByRole('button', { name: 'Synchronize', exact: true })).toBeVisible();
  expect(await italian(page)).toEqual([]);
  expect(await languages(page)).toEqual(['it', 'en']);
});
