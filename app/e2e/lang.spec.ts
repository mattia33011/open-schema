import { readFileSync } from 'node:fs';
import { expect, test, type Page } from '@playwright/test';
import { NAMES, say, speak, untranslated } from './languages';
import type { CompareChange, ProjectView, ReviewItem, Table } from '../src/api/bindings';

// Nothing chosen yet, on an Italian system: the interface is in English all the same.
test.use({ locale: 'it-IT', storageState: { cookies: [], origins: [] } });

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
const change = (id: string, name: string, side: CompareChange['side'], project: string | null, db: string | null): CompareChange => ({ id, key: { name: { schema: 'shop', name }, part: { kind: 'Table' } }, side, project, db, rename: null, blocked: null, maybe_same: false });
const STATE = {
  view: VIEW, calls: [],
  ds: { datasources: [{ id: 'dev', name: 'Shop dev', dialect: 'postgres', host: 'localhost', port: 5432, database: 'shop_dev', user: 'dev', ssl: 'prefer' }], environments: [{ name: 'dev', color: '#4FC48D', protected: false, datasource: 'dev' }], protected: {}, baselines: {}, path: '/home/u/datasources.yaml' },
  compare: { id: 'dev', name: 'Shop dev', env: 'dev', protected: false, read_only: false, database: 'shop_dev', version: '17.2', ms: 600, first: true, synced_at: null, ignored: 0, unnamed: 0, warnings: [], uncommitted: [], changes: [change('a', 'coupons', 'Db', null, 'CREATE TABLE shop.coupons (id bigint);'), change('b', 'gift_cards', 'Project', 'CREATE TABLE shop.gift_cards (id bigint);', null)] },
  steps: [{ sql: 'CREATE TABLE shop.gift_cards (id bigint);', item: 'b', destructive: false, note: null, phase: 'inside', restores: false, impact: null }],
  git: { info: { installed: true, repo: true, user_name: 'Ada', user_email: 'ada@example.com', configured: true, branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0, remotes: ['origin'], changed: ['schema/shop/orders.sql'], conflicts: [], merging: false, stash: false } },
  agents: { agents: [{ id: 'claude', name: 'Claude Code', bin: 'claude', launch: 'claude', file: '.mcp.json', steps: 'Start the server.', prompt_arg: '', found: true, linked: false }], command: null },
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
  return texts.filter((t) => !Object.values(NAMES).includes(t) && ITALIAN.test(t));
}

async function boot(page: Page, extra = {}) {
  await page.addInitScript((state) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = state; }, { ...STATE, ...extra });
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

test('the end of a shell is said in the language of the interface', async ({ page }) => {
  // Without WebGL the terminal draws its text in the page, where it can be read.
  await page.addInitScript(() => {
    const get = HTMLCanvasElement.prototype.getContext;
    HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, type: string, ...rest: unknown[]) {
      return type === 'webgl2' ? null : get.call(this, type as '2d', ...(rest as []));
    } as typeof get;
  });
  await boot(page, { shellExits: true, view: { ...VIEW, review: [] } }); // nothing to review: the panel holds only the terminal
  await page.getByRole('button', { name: /Open Project/ }).click();
  await page.locator('.topbar .agent-btn').click();
  await page.getByRole('menuitem', { name: 'Terminal only' }).click();
  const screen = page.locator('.term-panel .xterm-rows');
  await expect(screen).toContainText('mock$');
  await page.keyboard.type('exit');
  await page.keyboard.press('Enter');
  await expect(screen).toContainText('[process ended]');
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
  let now = 'en';
  await expect(page.locator('html')).toHaveAttribute('lang', 'en');
  // On the start screen, one after the other; every choice is there after a restart.
  for (const next of ['it', 'es', 'fr', 'de', 'nl', 'en', 'de']) {
    await page.getByRole('button', { name: `${say(now, 'Lingua', 'Language')}: ${NAMES[now]}` }).click();
    await expect(page.getByRole('menuitemradio')).toHaveText(Object.values(NAMES));
    await expect(page.getByRole('menuitemradio', { name: NAMES[now] })).toHaveAttribute('aria-checked', 'true');
    await page.getByRole('menuitemradio', { name: NAMES[next] }).click();
    for (const reload of [false, true]) {
      if (reload) await page.reload();
      await expect(page.getByRole('button', { name: say(next, 'Apri Progetto', 'Open Project') })).toBeVisible();
      await expect(page.locator('html')).toHaveAttribute('lang', next);
    }
    expect(await languages(page)).toEqual([next]); // told to the core at the start too
    now = next;
  }
  // From the menu, with a Project open.
  await page.getByRole('button', { name: say(now, 'Apri Progetto', 'Open Project') }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  await page.locator('.topbar').getByRole('button', { name: say(now, 'Altre azioni', 'More actions') }).click();
  await page.getByRole('menuitem', { name: say(now, 'Lingua', 'Language') }).click();
  await page.getByRole('menuitemradio', { name: 'English' }).click();
  await expect(page.getByRole('button', { name: 'Synchronize', exact: true })).toBeVisible();
  expect(await italian(page)).toEqual([]);
  expect(await languages(page)).toEqual(['de', 'en']);
});

test('what is new is shown before an update, in the language of the user', async ({ context }) => {
  const notes = Object.fromEntries(Object.keys(NAMES).map((l) => [l, readFileSync(new URL(`../../docs/release-notes${l === 'en' ? '' : `.${l}`}.md`, import.meta.url), 'utf8')]));
  for (const l of Object.keys(NAMES)) {
    const p = await context.newPage();
    await speak(p, l);
    await boot(p, { update: { version: '0.2.0', notes } });
    await p.getByRole('button', { name: say(l, 'Aggiorna…', 'Update…') }).click();
    const region = p.getByRole('region', { name: say(l, 'Novità', "What's new") });
    await expect(region).toHaveAttribute('lang', l);
    await expect(region.getByRole('listitem')).toHaveText(notes[l].split('\n').filter((x) => x.startsWith('- ')).map((x) => x.slice(2).replace(/[`]|\*\*/g, '')));
    await expect(p.getByRole('button', { name: say(l, 'Aggiorna e riavvia', 'Update and restart') })).toBeInViewport();
    if (process.env.SHOTS) await p.screenshot({ path: `${process.env.SHOTS}/${l}.png` });
    await p.close();
  }
});

test('notes that are not translated are shown in English', async ({ page }) => {
  await speak(page, 'fr');
  await boot(page, { update: { version: '0.2.0', notes: { en: '- Only English' } } });
  await page.getByRole('button', { name: say('fr', 'Aggiorna…', 'Update…') }).click();
  await expect(page.locator('.upd-notes[lang=en]')).toHaveText('Only English');
});

for (const lang of ['es', 'fr', 'de', 'nl']) {
  test(`the main screens in ${NAMES[lang]}: no text left in English or Italian`, async ({ page }) => {
    await speak(page, lang);
    await boot(page);
    /** Texts on screen that are the English or Italian form of one that reads differently in this language. */
    const left = async () => {
      const seen = await page.evaluate(() => {
        const out: string[] = [];
        const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
        while (walk.nextNode()) if (!/^(SCRIPT|STYLE)$/.test(walk.currentNode.parentElement!.tagName)) out.push(walk.currentNode.textContent!.trim());
        return out;
      });
      return seen.filter((t) => untranslated(lang, t) || /\b(della|Progetto|Chiudi|Sincronizza|tabella)\b/.test(t));
    };
    expect(await left(), 'start screen').toEqual([]);
    await page.getByRole('button', { name: say(lang, 'Apri Progetto', 'Open Project') }).click();
    await expect(page.locator('.tnode')).toHaveCount(2);
    await page.locator('.tnode').filter({ hasText: 'paid_at' }).getByText('orders', { exact: true }).click();
    await expect(page.locator('.inspector')).toBeVisible();
    expect(await left(), 'diagram, review and inspector').toEqual([]);
    await page.keyboard.press('Escape');
    await page.getByRole('button', { name: say(lang, 'Sincronizza', 'Synchronize'), exact: true }).click();
    await expect(page.getByRole('dialog')).toBeVisible();
    expect(await left(), 'synchronize').toEqual([]);
  });
}
