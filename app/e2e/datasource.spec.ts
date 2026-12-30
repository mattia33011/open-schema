import { expect, test, type Page } from '@playwright/test';
import { viaMore, viaSync } from './menus';
import type { CompareChange, Datasource, ProjectView, Step } from '../src/api/bindings';
import type { CompareView, DatasourcesView, Outcome } from '../src/api/core';
import { POSTGRES, SQLITE } from '../src/e2e/dialects';
import real from '../src/e2e/sqlite_apply.json' with { type: 'json' };

const customers = { name: { schema: 'shop', name: 'customers' }, columns: [{ name: 'id', data_type: 'bigint', not_null: true, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] }], constraints: [], foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [] };
const VIEW: ProjectView = { root: '/tmp/progetto', name: 'progetto', tables: [customers], objects: [], diagrams: {}, issues: [], can_undo: false, can_redo: false };
const shop = (id: string, extra: Partial<Datasource> = {}): Datasource => ({ id, name: `Shop ${id}`, dialect: 'postgres', host: 'localhost', port: 5432, database: 'shop_dev', user: 'dev', ssl: 'prefer', ...extra });
const DS: DatasourcesView = {
  datasources: [shop('shop-dev'), shop('shop-ro', { read_only: true })],
  environments: [{ name: 'dev', color: '#4FC48D', protected: false, datasource: 'shop-dev' }, { name: 'prod', color: null, protected: true, datasource: 'shop-ro' }, { name: 'staging', color: null, protected: false, datasource: null }],
  protected: {}, baselines: {}, path: '/home/u/.config/open-schema/datasources.yaml',
};
const q = (name: string, schema = 'shop') => ({ schema, name });
const change = (id: string, part: CompareChange['key']['part'], side: CompareChange['side'], project: string | null, db: string | null, name = 'orders', extra: Partial<CompareChange> = {}): CompareChange =>
  ({ id, key: { name: q(name), part }, side, project, db, rename: null, blocked: null, maybe_same: false, ...extra });
const CHANGES: CompareChange[] = [
  change('table:shop.coupons', { kind: 'Table' }, 'Db', null, 'CREATE TABLE shop.coupons (id bigint);', 'coupons'),
  change('table:shop.legacy_carts', { kind: 'Table' }, 'Db', 'CREATE TABLE shop.legacy_carts (id bigint);', null, 'legacy_carts'),
  change('table:shop.customers_v2', { kind: 'Table' }, 'Db', 'CREATE TABLE shop.customers_old (id bigint);', 'CREATE TABLE shop.customers_v2 (id bigint);', 'customers_v2', { rename: { from: 'shop.customers_old', proposed: true } }),
  change('column:shop.orders.total', { kind: 'Column', name: 'total' }, 'Db', 'total numeric(10,2)', 'total numeric(12,2)'),
  change('column:shop.orders.status', { kind: 'Column', name: 'status' }, 'Conflict', 'status text', 'status varchar(8)'),
  change('table:shop.gift_cards', { kind: 'Table' }, 'Project', 'CREATE TABLE shop.gift_cards (id bigint);', null, 'gift_cards'),
  change('constraint:shop.orders:chk', { kind: 'Constraint', name: 'chk' }, 'Project', 'CHECK (total >= 0)', null),
  change('column:shop.customers.legacy_points', { kind: 'Column', name: 'legacy_points' }, 'Project', null, 'legacy_points integer', 'customers'),
  change('table:shop.blocked', { kind: 'Table' }, 'Project', 'CREATE TABLE shop.blocked ();', null, 'blocked', { blocked: 'Errori di lint: esclusa da Applica' }),
  change('index:shop.orders:i1', { kind: 'Index', name: 'i1' }, 'TwoWay', 'CREATE INDEX i1', 'CREATE INDEX i1 ON shop.orders (id)'),
];
const CMP: CompareView = {
  id: 'shop-dev', name: 'Shop shop-dev', env: 'dev', protected: false, read_only: false, database: 'shop_dev', version: '16.4', ms: 600, first: true, synced_at: null,
  changes: CHANGES, ignored: 0, unnamed: 0, warnings: [], uncommitted: [],
};
const step = (item: string, sql: string, extra: Partial<Step> = {}): Step => ({ sql, item, destructive: false, note: null, phase: 'inside', restores: false, impact: null, ...extra });
const STEPS: Step[] = [
  step('table:shop.gift_cards', 'CREATE TABLE shop.gift_cards (id bigint);'),
  step('constraint:shop.orders:chk', 'ALTER TABLE shop.orders ADD CONSTRAINT chk CHECK (total >= 0);'),
  step('column:shop.orders.status', 'ALTER TABLE shop.orders ALTER COLUMN status TYPE text;'),
  step('column:shop.customers.legacy_points', 'ALTER TABLE shop.customers DROP COLUMN legacy_points;', { destructive: true, note: 'elimina i dati di 48212 righe' }),
];

type Call = { cmd: string; args: Record<string, unknown> };
async function boot(page: Page, extra: Record<string, unknown> = {}) {
  await page.addInitScript((state) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = state; }, { view: VIEW, calls: [], ds: DS, compare: CMP, steps: STEPS, test: { version: '16.4', latency_ms: 12, database: 'shop_dev', user: 'dev', superuser: false, can_create: true, read_only: false, ssl: true }, ...extra });
  await page.goto('/');
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.getByRole('button', { name: 'Ambiente', exact: true })).toBeVisible();
}
const calls = (page: Page) => page.evaluate(() => (window as unknown as { __OPEN_SCHEMA_E2E__: { calls: Call[] } }).__OPEN_SCHEMA_E2E__.calls);
const last = async (page: Page, cmd: string) => (await calls(page)).filter((c) => c.cmd === cmd).at(-1)?.args;
const dialog = (page: Page, name: string) => page.getByRole('dialog', { name });
/** The single "Sincronizza" button asks which way first. */
async function openWay(page: Page, way: string, schemas = ['shop']) {
  await page.getByRole('button', { name: 'Sincronizza', exact: true }).click();
  await dialog(page, 'Sincronizza').getByRole('button', { name: way }).click();
  const pick = dialog(page, way);
  for (const s of schemas) await pick.getByLabel(`Leggi lo schema ${s}`).check();
  await pick.getByRole('button', { name: `Leggi ${schemas.length} schema` }).click();
}
const pre = (d: ReturnType<typeof dialog>, name: string) => d.locator(`pre[aria-label="${name}"]`);
async function choose(page: Page, list: ReturnType<Page['getByRole']>, option: string) {
  await list.click();
  await page.getByRole('listbox').getByRole('option', { name: option, exact: true }).click();
}

test('configures a datasource, tests the connection and links an environment', async ({ page }) => {
  await boot(page);
  await viaMore(page, 'Datasource…');
  const d = dialog(page, 'Datasource');
  await expect(d.getByText('/home/u/.config/open-schema/datasources.yaml')).toBeVisible();
  await d.getByRole('button', { name: 'Aggiungi' }).click();
  await d.getByLabel('Id', { exact: true }).fill('shop-new');
  await d.getByLabel('Database', { exact: true }).fill('shop_new');
  await d.getByLabel('Utente', { exact: true }).fill('dev');
  await d.getByLabel('Host', { exact: true }).fill('');
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect(d.getByRole('alert')).toContainText('host mancante');
  await d.getByLabel('Host', { exact: true }).fill('localhost');
  await d.getByRole('button', { name: /^SSL e tunnel SSH/ }).click(); // closed until something in it is set
  await choose(page, d.getByRole('combobox', { name: 'SSL', exact: true }), 'verify-full');
  await d.getByRole('button', { name: /^Ruoli e filtri/ }).click();
  await d.getByLabel('Mappa dei ruoli (logico = reale)').fill('app = shop_app');
  await d.getByLabel('Escludi (un glob per riga)').fill('shop.tmp_*\nshop.old_*');
  await d.getByLabel('Password', { exact: true }).fill('segreta');
  await d.getByRole('button', { name: 'Test connessione' }).click();
  await expect(d.getByRole('status', { name: 'Esito del test' })).toContainText('Connessione riuscita');
  await expect(d.getByRole('status', { name: 'Esito del test' })).toContainText('PostgreSQL 16.4 · 12 ms');
  expect(await last(page, 'ds_test')).toMatchObject({ password: 'segreta', ds: { id: 'shop-new', ssl: 'verify-full', role_map: { app: 'shop_app' }, exclude: ['shop.tmp_*', 'shop.old_*'] } });
  await d.getByLabel('Salva password').check();
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect(d.getByRole('list', { name: 'Datasource' }).getByRole('listitem')).toHaveCount(3);
  expect(await last(page, 'ds_save')).toMatchObject({ previous: null, ds: { id: 'shop-new', port: 5432, host: 'localhost' } });
  // "Salva password": the password goes to the keyring, never into the form's save.
  expect(await last(page, 'ds_password')).toEqual({ id: 'shop-new', password: 'segreta' });
  await expect(d.getByLabel('Password', { exact: true })).toHaveValue('');
  await expect(d.getByLabel('Salva password')).toBeChecked();
  await d.getByLabel('Salva password').uncheck();
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect.poll(async () => (await last(page, 'ds_password'))?.password).toBeNull();
  // The environment is chosen here, and given with the save.
  await choose(page, d.getByRole('combobox', { name: 'Ambiente' }), 'staging');
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect.poll(() => last(page, 'target_set')).toEqual({ env: 'staging', id: 'shop-new' });
  await d.getByRole('button', { name: 'Elimina…' }).click();
  await page.getByRole('button', { name: 'Elimina', exact: true }).click();
  expect(await last(page, 'ds_delete')).toEqual({ id: 'shop-new' });
});

test('environments: add, rename, protect, link and remove, saved together', async ({ page }) => {
  await boot(page);
  const chip = page.getByRole('button', { name: 'Ambiente', exact: true });
  await chip.click();
  await page.getByRole('menuitem', { name: 'Gestisci ambienti…' }).click();
  const d = dialog(page, 'Ambienti');
  const rows = d.getByRole('list', { name: 'Ambienti' }).getByRole('listitem');
  const before = await rows.count();
  await d.getByLabel("Nome dell'ambiente 1").fill('locale');
  await d.getByRole('button', { name: 'Aggiungi ambiente' }).click();
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect(d.getByRole('alert')).toHaveText('Ogni ambiente ha bisogno di un nome');
  await d.getByLabel(`Nome dell'ambiente ${before + 1}`).fill('locale');
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect(d.getByRole('alert')).toHaveText('Ci sono due ambienti con il nome locale');
  await d.getByLabel(`Nome dell'ambiente ${before + 1}`).fill('demo');
  await choose(page, d.getByRole('combobox', { name: 'Colore di demo' }), 'Viola');
  await d.getByLabel('demo protetto').check();
  // One datasource serves one environment: the first loses it.
  await choose(page, d.getByRole('combobox', { name: 'Datasource per demo' }), 'Shop shop-dev');
  await expect(d.getByRole('combobox', { name: 'Datasource per locale' })).toHaveText('(nessuno)');
  await d.getByRole('button', { name: "Togli l'ambiente staging" }).click();
  await expect(rows).toHaveCount(before);
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect(d).toBeHidden();
  const { envs } = (await last(page, 'envs_save')) as { envs: { name: string }[] };
  expect(envs[0]).toMatchObject({ name: 'locale', datasource: null });
  expect(envs.at(-1)).toEqual({ name: 'demo', color: '#c58cf5', protected: true, datasource: 'shop-dev' });
  expect(envs.map((e) => e.name)).not.toContain('staging');
  // The chosen environment is still the one that was renamed.
  await expect(chip).toContainText('locale');
});

test('a failed test shows the server error and bad input stays in the form', async ({ page }) => {
  await boot(page, { test: 'password authentication failed for user "dev"' });
  await viaMore(page, 'Datasource…');
  const d = dialog(page, 'Datasource');
  await d.getByRole('button', { name: 'Test connessione' }).click();
  await expect(d.getByRole('status', { name: 'Esito del test' })).toContainText('password authentication failed');
  await d.getByLabel('Porta', { exact: true }).fill('abc');
  await d.getByRole('button', { name: 'Salva', exact: true }).click();
  await expect(d.getByRole('alert')).toContainText('porta');
  await d.getByLabel('Porta', { exact: true }).fill('5432');
  await d.getByRole('button', { name: /^Ruoli e filtri/ }).click();
  await d.getByLabel('Mappa dei ruoli (logico = reale)').fill('sbagliato');
  await d.getByRole('button', { name: 'Test connessione' }).click();
  await expect(d.getByRole('status', { name: 'Esito del test' })).toContainText('Ruolo non valido');
});

test('the environment is remembered and without a datasource the buttons are disabled', async ({ page }) => {
  await boot(page);
  await expect(page.getByRole('button', { name: 'Ambiente', exact: true })).toContainText('Shop shop-dev');
  await page.getByRole('button', { name: 'Ambiente', exact: true }).click();
  await page.getByRole('menuitemradio', { name: 'staging' }).click();
  const sync = page.getByRole('button', { name: 'Sincronizza', exact: true });
  await expect(page.getByRole('button', { name: 'Ambiente', exact: true })).toContainText('Collega un datasource');
  await expect(sync).toBeDisabled();
  await expect(sync).toHaveAttribute('title', /Collega un datasource/);
  await page.getByRole('button', { name: 'Opzioni di sincronizzazione' }).click();
  await expect(page.getByRole('menuitem', { name: 'Confronta con il database' })).toBeDisabled();
  await page.keyboard.press('Escape');
  await page.reload();
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.getByRole('button', { name: 'Ambiente', exact: true })).toContainText('staging');
});

test('the environment menu shows the datasource of each environment and connects one', async ({ page }) => {
  await boot(page);
  const chip = page.getByRole('button', { name: 'Ambiente', exact: true });
  await chip.click();
  await expect(page.getByRole('menuitemradio', { name: /^prod/ })).toContainText('Shop shop-ro');
  await page.getByRole('menuitemradio', { name: /^staging/ }).click();
  await chip.click();
  await expect(page.getByRole('menuitemradio', { name: /^staging/ })).toContainText('nessun datasource');
  await expect(page.getByText('Datasource per staging')).toBeVisible();
  await page.getByRole('menuitemradio', { name: 'Shop shop-dev', exact: true }).click();
  expect(await last(page, 'target_set')).toEqual({ env: 'staging', id: 'shop-dev' });
});

test('SSL, roles and filters are open only when they hold something', async ({ page }) => {
  await boot(page, { ds: { ...DS, datasources: [shop('shop-dev'), shop('shop-ro', { ssl: 'require', exclude: ['shop.tmp_*'] })] } });
  await viaMore(page, 'Datasource…');
  const d = dialog(page, 'Datasource');
  const ssl = d.getByRole('button', { name: /^SSL e tunnel SSH/ }), filters = d.getByRole('button', { name: /^Ruoli e filtri/ });
  await expect(ssl).toHaveAttribute('aria-expanded', 'false');
  await expect(ssl).toContainText('SSL prefer');
  await expect(filters).toHaveAttribute('aria-expanded', 'false');
  await d.getByRole('listitem').filter({ hasText: 'Shop shop-ro' }).click();
  await expect(ssl).toHaveAttribute('aria-expanded', 'true');
  await expect(d.getByLabel('Escludi (un glob per riga)')).toHaveValue('shop.tmp_*');
});

test('Sync: groups, a conflict, a guessed rename and "Ignora sempre"', async ({ page }) => {
  await boot(page);
  await openWay(page, 'Importa nel Progetto dal database');
  const d = dialog(page, 'Sincronizza dal datasource');
  await expect(d).toContainText('shop_dev');
  await expect(d).toContainText('PostgreSQL 16.4');
  await expect(d).toContainText('Letto alle');
  await expect(d).toContainText('0,6 s');
  await expect(d.getByText('+ 1 aggiunte')).toBeVisible();
  await expect(d.getByText('− 1 rimosse')).toBeVisible();
  await expect(d.getByText('! 1 conflitti')).toBeVisible();
  await expect(d.getByText('Prima sincronizzazione')).toBeVisible();
  for (const g of ['Tabelle aggiunte nel database', 'Tabelle rimosse dal database', 'shop.orders', 'Conflitti']) await expect(d.getByRole('region', { name: g })).toBeVisible();
  // First Sync: the removal is not preselected.
  await expect(d.getByLabel('Seleziona shop.legacy_carts')).not.toBeChecked();
  await expect(d.getByLabel('Seleziona shop.coupons')).toBeChecked();
  await expect(d.getByText('4 di 6 selezionate')).toBeVisible();
  // Both texts of an item.
  await d.getByRole('button', { name: 'Dettaglio shop.coupons' }).click();
  await expect(pre(d, 'Database')).toContainText('CREATE TABLE shop.coupons');
  await expect(pre(d, 'Progetto')).toContainText('assente');
  // A guessed rename: "No, sono due oggetti" splits it.
  const rename = d.getByRole('group', { name: /È un rename\?/ });
  await expect(rename.getByRole('button', { name: /Rename da shop.customers_old/ })).toHaveAttribute('aria-pressed', 'true');
  await rename.getByRole('button', { name: 'No, sono due oggetti' }).click();
  // The conflict: three choices, nothing taken until one is chosen.
  const choice = d.getByRole('group', { name: /Scelta per/ });
  await expect(choice.getByRole('button', { name: 'Ignora per ora' })).toHaveAttribute('aria-pressed', 'true');
  await choice.getByRole('button', { name: 'Prendi il DB' }).click();
  await expect(d.getByText('5 di 6 selezionate')).toBeVisible();
  await d.getByRole('button', { name: 'Ignora sempre shop.orders · colonna total' }).click();
  await expect(d.getByText('4 di 6 selezionate')).toBeVisible();
  await d.getByRole('button', { name: 'Importa 4 modifiche' }).click();
  await expect(d).toHaveCount(0);
  const args = await last(page, 'sync_import');
  expect(args).toEqual({
    choice: { import: ['table:shop.coupons', 'table:shop.customers_v2', 'index:shop.orders:i1', 'column:shop.orders.status'], keep_project: [], split: ['table:shop.customers_v2'] },
    ignore: ['shop.orders.total'],
  });
});

test('Sync: the conflict can stay with the Project and select-all works', async ({ page }) => {
  await boot(page, { compare: { ...CMP, first: false } });
  await openWay(page, 'Importa nel Progetto dal database');
  const d = dialog(page, 'Sincronizza dal datasource');
  await expect(d.getByLabel('Seleziona shop.legacy_carts')).toBeChecked();
  await d.getByRole('button', { name: 'Deseleziona tutto' }).click();
  await expect(d.getByText('0 di 6 selezionate')).toBeVisible();
  await expect(d.getByRole('button', { name: 'Importa 0 modifiche' })).toBeDisabled();
  await d.getByRole('group', { name: /Scelta per/ }).getByRole('button', { name: 'Tieni il Progetto' }).click();
  await d.getByRole('button', { name: 'Importa 0 modifiche' }).click();
  expect((await last(page, 'sync_import'))?.choice).toEqual({ import: [], keep_project: ['column:shop.orders.status'], split: [] });
});

test('Sync shows a connection error and the identical case', async ({ page }) => {
  await boot(page, { compare: 'Connessione: nessuna risposta entro 15 s' });
  await page.getByRole('button', { name: 'Sincronizza', exact: true }).click();
  await dialog(page, 'Sincronizza').getByRole('button', { name: 'Importa nel Progetto dal database' }).click();
  await expect(dialog(page, 'Importa nel Progetto dal database').getByRole('alert')).toContainText('nessuna risposta');
});

test('Apply: destructive step, protected confirmation, outcome and log', async ({ page }) => {
  await boot(page, { compare: { ...CMP, protected: true, env: 'prod', uncommitted: ['schema/shop/orders.sql'], warnings: ['Connessione senza SSL su un ambiente protetto'] } });
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  await expect(d).toContainText('shop_dev');
  await expect(d.getByText('Connessione senza SSL')).toBeVisible();
  await expect(d.getByText('modifiche non committate: schema/shop/orders.sql')).toBeVisible();
  // The plan is first built with everything, then the destructive item is unchecked and the plan rebuilt.
  await expect(d.getByLabel('Seleziona colonna legacy_points')).not.toBeChecked();
  await expect(d.getByLabel('Script DDL')).toContainText('CREATE TABLE shop.gift_cards');
  await expect(d.getByLabel('Script DDL')).not.toContainText('DROP COLUMN');
  await expect(d.getByRole('alert').filter({ hasText: 'operazion' })).toHaveCount(0);
  const plans = (await calls(page)).filter((c) => c.cmd === 'plan_build').map((c) => c.args.selected as string[]);
  expect(plans[0]).toContain('column:shop.customers.legacy_points');
  expect(plans.at(-1)).not.toContain('column:shop.customers.legacy_points');
  // Blocked items are listed, disabled, with the reason.
  await expect(d.getByLabel('Seleziona shop.blocked')).toBeDisabled();
  await expect(d.getByText('Errori di lint: esclusa da Applica')).toBeVisible();
  // Items with a possible failure keep the destructive one apart; the options are there.
  await expect(d.getByLabel('Esegui in un’unica transazione')).toBeChecked();
  await d.getByLabel('CREATE INDEX CONCURRENTLY').check();
  await expect.poll(async () => (await last(page, 'plan_build'))?.options).toMatchObject({ concurrently: true, single_transaction: true, not_valid: false });
  // Choosing the destructive item raises the banner; Esegui needs the confirmation and the typed name.
  await d.getByLabel('Seleziona colonna legacy_points').check();
  await expect(d.getByRole('alert').filter({ hasText: '1 operazione distruttiva' })).toContainText('elimina i dati di 48212 righe');
  await expect(d.getByLabel('Script DDL')).toContainText('DISTRUTTIVA');
  const run = d.getByRole('button', { name: 'Esegui', exact: true });
  await expect(run).toBeDisabled();
  await d.getByLabel('Digita shop_dev per confermare').fill('shop_de');
  await d.getByLabel('Confermo le operazioni distruttive').check();
  await expect(run).toBeDisabled();
  await d.getByLabel('Digita shop_dev per confermare').fill('shop_dev');
  await expect(run).toBeEnabled();
  // Export and copy.
  await d.getByRole('button', { name: 'Esporta .sql' }).click();
  expect(await last(page, 'save_text')).toMatchObject({ name: 'shop_dev.sql', content: expect.stringContaining('DROP COLUMN legacy_points') });
  await run.click();
  expect((await last(page, 'apply_run'))).toMatchObject({ confirm: 'shop_dev', destructive: true, token: expect.any(Number) });
  const out = dialog(page, 'Script applicato a shop_dev');
  await expect(out).toContainText('3 istruzioni eseguite in 1,84 s · 1 avviso · transazione confermata');
  await expect(out.locator('[data-status=Ok]')).toHaveCount(3);
  await expect(out).toContainText('12.408 righe');
  await expect(out).toContainText('NOTICE: tabella riscritta');
  await out.getByRole('button', { name: 'Scarica log' }).click();
  expect(await last(page, 'save_text')).toMatchObject({ name: 'shop_dev.log', content: 'log dell’esecuzione' });
  await out.getByRole('button', { name: 'Chiudi', exact: true }).first().click();
  await expect(out).toHaveCount(0);
});

test('Apply: a failure is shown per statement', async ({ page }) => {
  await boot(page, { failAt: 'constraint:shop.orders:chk' });
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  await d.getByRole('group', { name: /Scelta per/ }).getByRole('button', { name: 'Tieni il Progetto' }).click();
  await expect(d.getByLabel('Script DDL')).toContainText('ALTER COLUMN status');
  await d.getByRole('button', { name: 'Esegui', exact: true }).click();
  const out = dialog(page, 'Esecuzione non riuscita su shop_dev');
  await expect(out).toContainText('Esecuzione interrotta');
  await expect(out.locator('[data-status=RolledBack]')).toHaveCount(1);
  await expect(out.locator('[data-status=Failed]')).toContainText('valore troppo lungo');
  await expect(out.locator('[data-status=Skipped]')).toHaveCount(1);
});

test('Apply: what fails after the database changed is a warning next to the outcome', async ({ page }) => {
  await boot(page, { applyWarning: 'Le modifiche sono nel database, ma la baseline non è stata aggiornata: disco pieno' });
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  await expect(d.getByLabel('Script DDL')).toContainText('CREATE TABLE shop.gift_cards');
  await d.getByRole('button', { name: 'Esegui', exact: true }).click();
  const out = dialog(page, 'Script applicato a shop_dev');
  await expect(out.getByRole('alert')).toContainText('la baseline non è stata aggiornata: disco pieno');
  await expect(out.locator('[data-status=Ok]').first()).toBeVisible();
});

test('Apply: phases, verifications and backup are in the outcome', async ({ page }) => {
  const row = (sql: string, phase: Outcome['steps'][number]['phase'], status: Outcome['steps'][number]['status']) => ({ sql, item: null, phase, status, ms: 2, rows: null, error: null, notices: [] });
  const outcome: Partial<Outcome> = {
    ok: false, backup: '/dati/shop-2026-12-29.db',
    steps: [row('PRAGMA foreign_keys = OFF;', 'before', 'Ok'), row('CREATE TABLE a (id int);', 'inside', 'RolledBack'), row('PRAGMA foreign_keys = ON;', 'after', 'Ok')],
    verifications: [{ what: 'Stesso numero di righe', status: 'Ok', ms: 1, error: null }, { what: 'Foreign key', status: 'Failed', ms: 1, error: '2 righe senza riferimento' }],
  };
  await boot(page, { outcome });
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  await expect(d.getByLabel('Script DDL')).toContainText('CREATE TABLE shop.gift_cards');
  await d.getByRole('button', { name: 'Esegui', exact: true }).click();
  const out = dialog(page, 'Esecuzione non riuscita su shop_dev');
  await expect(out).toContainText('verifica non riuscita · modifiche annullate (rollback)');
  await expect(out.getByRole('status')).toContainText('Backup: /dati/shop-2026-12-29.db');
  await expect(out.getByText('prima della transazione')).toHaveCount(1);
  await expect(out.getByText('dopo la transazione')).toHaveCount(1);
  const checks = out.getByRole('region', { name: 'Verifiche' });
  await expect(checks.locator('[data-status=Ok]')).toContainText('Superata');
  await expect(checks.locator('[data-status=Failed]')).toContainText('2 righe senza riferimento');
});

test('Apply: a read-only datasource cannot run', async ({ page }) => {
  await boot(page, { compare: { ...CMP, read_only: true } });
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  await expect(d.getByText('Datasource in sola lettura')).toBeVisible();
  await expect(d.getByLabel('Script DDL')).toContainText('CREATE TABLE shop.gift_cards');
  await expect(d.getByRole('button', { name: 'Esegui', exact: true })).toBeDisabled();
  await expect(d.getByRole('button', { name: 'Esporta .sql' })).toBeEnabled();
});

test('the conflict is in Sync and in Apply: keep the Project or take the database', async ({ page }) => {
  await boot(page);
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  const choice = d.getByRole('group', { name: /Scelta per/ });
  await expect(d.getByLabel('Script DDL')).not.toContainText('ALTER COLUMN status');
  await choice.getByRole('button', { name: 'Tieni il Progetto' }).click();
  await expect(d.getByLabel('Script DDL')).toContainText('ALTER COLUMN status');
  expect(((await last(page, 'plan_build'))?.selected as string[])).toContain('column:shop.orders.status');
  const before = (await calls(page)).filter((c) => c.cmd === 'compare_run').length;
  await choice.getByRole('button', { name: 'Prendi il DB' }).click();
  expect(await last(page, 'sync_import')).toEqual({ choice: { import: ['column:shop.orders.status'], keep_project: [], split: [] }, ignore: [] });
  await expect.poll(async () => (await calls(page)).filter((c) => c.cmd === 'compare_run').length).toBe(before + 1);
});

test('Diff lists every change by side, read-only', async ({ page }) => {
  await boot(page);
  await viaSync(page, 'Confronta con il database');
  const d = dialog(page, 'Confronta con il database');
  for (const g of ['Solo nel Progetto (da applicare al database)', 'Solo nel database (da importare)', 'Conflitti', 'Da allineare (senza una base di confronto)']) await expect(d.getByRole('region', { name: g })).toBeVisible();
  await expect(d.getByRole('checkbox')).toHaveCount(0);
  await d.getByRole('button', { name: 'Dettaglio shop.orders · colonna status' }).click();
  await expect(pre(d, 'Progetto')).toContainText('status text');
  await expect(pre(d, 'Database')).toContainText('status varchar(8)');
  await page.keyboard.press('Escape');
  await expect(d).toHaveCount(0);
});

test('Sync and Diff by schema: one checkbox takes or leaves a whole schema', async ({ page }) => {
  const hr = (id: string, name: string) => change(id, { kind: 'Table' }, 'Db', null, `CREATE TABLE hr.${name} (id bigint);`, name, { key: { name: q(name, 'hr'), part: { kind: 'Table' } } });
  await boot(page, { compare: { ...CMP, first: false, changes: [CHANGES[0], hr('table:hr.staff', 'staff'), hr('table:hr.shifts', 'shifts')] } });
  await openWay(page, 'Importa nel Progetto dal database', ['hr', 'shop']);
  const d = dialog(page, 'Sincronizza dal datasource');
  const hrs = d.getByRole('region', { name: 'Schema hr' });
  await expect(d.getByRole('region', { name: 'Schema shop' })).toBeVisible();
  await expect(hrs.getByLabel('Seleziona tutto lo schema hr')).toBeChecked();
  await hrs.getByLabel('Seleziona tutto lo schema hr').uncheck();
  await expect(hrs.getByLabel('Seleziona hr.staff')).not.toBeChecked();
  await expect(hrs.getByLabel('Seleziona hr.shifts')).not.toBeChecked();
  await expect(d.getByLabel('Seleziona shop.coupons')).toBeChecked();
  await hrs.getByLabel('Seleziona hr.staff').check();
  await expect(hrs.getByLabel('Seleziona tutto lo schema hr')).not.toBeChecked();
  await hrs.getByLabel('Seleziona hr.staff').uncheck();
  // Collapsing hides the rows but keeps the selection.
  await d.getByRole('button', { name: 'Comprimi lo schema hr' }).click();
  await expect(hrs.getByLabel('Seleziona hr.staff')).toBeHidden();
  await expect(hrs.getByText('0/2 selezionate')).toBeVisible();
  await d.getByRole('button', { name: 'Espandi lo schema hr' }).click();
  await expect(hrs.getByLabel('Seleziona hr.staff')).toBeVisible();
  await d.getByRole('button', { name: 'Importa 1 modifica' }).click();
  expect((await last(page, 'sync_import'))?.choice).toEqual({ import: ['table:shop.coupons'], keep_project: [], split: [] });
});

test('Diff groups by schema', async ({ page }) => {
  const staff = change('table:hr.staff', { kind: 'Table' }, 'Db', null, 'CREATE TABLE hr.staff (id bigint);', 'staff', { key: { name: q('staff', 'hr'), part: { kind: 'Table' } } });
  await boot(page, { compare: { ...CMP, changes: [CHANGES[0], staff] } });
  await viaSync(page, 'Confronta con il database');
  const diff = dialog(page, 'Confronta con il database');
  await expect(diff.getByRole('region', { name: 'Schema hr' })).toContainText('hr.staff');
  await expect(diff.getByRole('region', { name: 'Schema shop' })).not.toContainText('hr.staff');
});

test('Apply by schema: one checkbox per schema, blocked items excluded', async ({ page }) => {
  await boot(page);
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  const shop = d.getByRole('region', { name: 'Schema shop' });
  const all = shop.getByLabel('Seleziona tutto lo schema shop');
  await expect(all).toBeEnabled(); // The first plan has settled the selection.
  await all.check();
  await expect(shop.getByLabel('Seleziona shop.gift_cards')).toBeChecked();
  await all.uncheck();
  await expect(shop.getByLabel('Seleziona shop.gift_cards')).not.toBeChecked();
  await expect(shop.getByLabel('Seleziona shop.blocked')).toBeDisabled();
});

test('Sync reads the schema names first and only the picked schemas after', async ({ page }) => {
  const hr = change('table:hr.staff', { kind: 'Table' }, 'Db', null, 'CREATE TABLE hr.staff (id bigint);', 'staff', { key: { name: q('staff', 'hr'), part: { kind: 'Table' } } });
  await boot(page, { compare: { ...CMP, first: false, changes: [CHANGES[0], hr] }, schemas: [{ name: 'hr', db_tables: 1, project_tables: 0 }, { name: 'shop', db_tables: 1, project_tables: 1 }, { name: 'old', db_tables: 0, project_tables: 2 }] });
  await page.getByRole('button', { name: 'Sincronizza', exact: true }).click();
  await dialog(page, 'Sincronizza').getByRole('button', { name: 'Importa nel Progetto dal database' }).click();
  const pick = dialog(page, 'Importa nel Progetto dal database');
  // Names only: nothing was compared yet, nothing is preselected.
  expect((await calls(page)).filter((c) => c.cmd === 'compare_run')).toHaveLength(0);
  await expect(pick.getByRole('button', { name: 'Leggi 0 schema' })).toBeDisabled();
  await expect(pick.getByText('solo nel Progetto')).toBeVisible();
  await pick.getByLabel('Leggi lo schema hr').check();
  await pick.getByRole('button', { name: 'Leggi 1 schema' }).click();
  expect(await last(page, 'compare_run')).toEqual({ id: 'shop-dev', schemas: ['hr'] });
  const d = dialog(page, 'Sincronizza dal datasource');
  await expect(d.getByRole('region', { name: 'Schema hr' })).toBeVisible();
  await expect(d.getByRole('region', { name: 'Schema shop' })).toHaveCount(0);
});

test('Leggi dati: 5 righe di default, con filtro e limite, e gli errori del server restano nel dialog', async ({ page }) => {
  await boot(page);
  await page.getByRole('button', { name: 'customers', exact: true }).first().click();
  await page.getByRole('complementary', { name: 'Proprietà tabella' }).getByRole('button', { name: 'Altre azioni' }).click();
  await page.getByRole('menuitem', { name: 'Leggi dati…' }).click();
  const d = page.getByRole('dialog', { name: /Dati di/ });
  await expect(d.getByRole('region', { name: 'Righe' }).locator('tbody tr')).toHaveCount(5); // default limit
  expect(await last(page, 'table_read')).toMatchObject({ id: 'shop-dev', schema: 'shop', name: 'customers', filter: '', limit: 5 });
  await expect(d.getByText('NULL')).toBeVisible();
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await d.getByRole('button', { name: 'Copia come CSV' }).click();
  await expect(d.getByRole('button', { name: 'Copiato' })).toBeVisible();
  const text = await page.evaluate(() => navigator.clipboard.readText());
  expect(text.split('\n')).toHaveLength(6); // header + 5 rows

  await d.getByLabel('Filtro').fill("status = 'open'");
  await d.getByLabel('Limite').fill('2');
  await d.getByRole('button', { name: 'Leggi' }).click();
  await expect(d.getByRole('region', { name: 'Righe' }).locator('tbody tr')).toHaveCount(2);
  expect(await last(page, 'table_read')).toMatchObject({ filter: "status = 'open'", limit: 2 });
  await expect(d.getByRole('status')).toHaveText('2 righe (limite 2)');

  await d.getByLabel('Limite').fill('0');
  await expect(d.getByRole('button', { name: 'Leggi' })).toBeDisabled();
  await d.getByLabel('Limite').fill('5');
  await d.getByLabel('Filtro').fill('boom = 1');
  await d.getByLabel('Filtro').press('Enter');
  await expect(d.getByRole('alert')).toContainText('column "boom" does not exist');
  await expect(d.getByRole('region', { name: 'Righe' })).toHaveCount(0);
});

test('Leggi dati from the table menu on the canvas; absent without a datasource', async ({ page }) => {
  await boot(page);
  await page.locator('.tnode').first().click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Leggi dati…' }).click();
  await expect(page.getByRole('dialog', { name: /Dati di/ })).toBeVisible();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Ambiente', exact: true }).click();
  await page.getByRole('menuitemradio', { name: 'staging' }).click();
  await page.locator('.tnode').first().click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Leggi dati…' })).toHaveCount(0);
});

test('a view that may be the same is marked and left to the user', async ({ page }) => {
  const v = change('view:shop.totals', { kind: 'Object', object: 'view' }, 'TwoWay', 'CREATE VIEW shop.totals AS SELECT count(*) FROM shop.orders;', 'CREATE VIEW shop.totals AS SELECT count(*) AS count FROM shop.orders;', 'totals', { maybe_same: true });
  await boot(page, { compare: { ...CMP, changes: [...CHANGES, v] } });
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  await expect(d.getByText('può essere la stessa')).toBeVisible();
  await expect(d.getByLabel('Seleziona shop.gift_cards')).toBeChecked();
  const box = d.getByLabel(/^Seleziona .*shop\.totals$/);
  await expect(box).not.toBeChecked();
  await box.check();
  await expect.poll(async () => (await last(page, 'plan_build'))?.selected).toEqual(expect.arrayContaining(['view:shop.totals']));
});

test('Apply: the selection cannot change until the first plan has unchecked the destructive items', async ({ page }) => {
  await boot(page, { planDelay: 1500 });
  await openWay(page, 'Importa nel database dal Progetto');
  const shop = dialog(page, 'Applica al database').getByRole('region', { name: 'Schema shop' });
  const all = shop.getByLabel('Seleziona tutto lo schema shop'), card = shop.getByLabel('Seleziona shop.gift_cards');
  await expect(all).toBeChecked();
  await expect(all).toBeDisabled();
  await expect(card).toBeDisabled();
  // The first plan arrives: the destructive item is out, and now a click does what it shows.
  await expect(all).toBeEnabled();
  await expect(shop.getByLabel('Seleziona colonna legacy_points')).not.toBeChecked();
  await all.check();
  await all.uncheck();
  await expect(card).not.toBeChecked();
});

test('Apply: when the first plan fails the selection can still change', async ({ page }) => {
  await boot(page, { planError: 'boom' });
  await openWay(page, 'Importa nel database dal Progetto');
  const d = dialog(page, 'Applica al database');
  await expect(d.getByRole('alert')).toContainText('boom');
  await d.getByLabel('Seleziona shop.gift_cards').uncheck();
});

test.describe('a database in a file, without schemas, roles and Apply options', () => {
  const dialects = [POSTGRES, SQLITE];
  const environments = [{ name: 'dev', color: null, protected: false, datasource: 'local' }, { name: 'staging', color: null, protected: false, datasource: null }];
  const extra = { dialects, view: { ...VIEW, dialect: 'sqlite' }, ds: { ...DS, datasources: [shop('local', { dialect: 'sqlite' }), shop('shop-dev')], environments } };

  test('the Datasource fields follow the kind of database', async ({ page }) => {
    await boot(page, extra);
    await viaMore(page, 'Datasource…');
    const d = dialog(page, 'Datasource');
    await expect(d).toContainText('Le connessioni a PostgreSQL, SQLite.');
    await expect(d.getByRole('button', { name: /^SSL e tunnel SSH/ })).toHaveCount(0);
    await d.getByRole('button', { name: /^Filtri/ }).click();
    await expect(d.getByLabel('Escludi (un glob per riga)')).toBeVisible();
    for (const l of ['Host', 'Porta', 'Database', 'Utente', 'Password', 'Mappa dei ruoli (logico = reale)', 'Ignora i proprietari']) await expect(d.getByLabel(l, { exact: true })).toHaveCount(0);
    await expect(d.getByRole('combobox', { name: 'SSL', exact: true })).toHaveCount(0);
    await expect(d.getByLabel('Sola lettura')).toBeVisible();
    // The kind of a saved datasource is shown, not changed; a new one starts from that of the Project.
    await expect(d.getByRole('combobox', { name: 'Tipo di database' })).toHaveCount(0);
    await d.getByRole('button', { name: 'Aggiungi' }).click();
    const kind = d.getByRole('combobox', { name: 'Tipo di database' });
    await expect(kind).toContainText('SQLite');
    await choose(page, kind, 'PostgreSQL');
    await expect(d.getByLabel('Host', { exact: true })).toBeVisible();
    await d.getByRole('button', { name: /^Ruoli e filtri/ }).click();
    await expect(d.getByLabel('Mappa dei ruoli (logico = reale)')).toBeVisible();
  });

  test('a file is chosen, made, checked and saved', async ({ page }) => {
    const report = { version: '3.51.0', latency_ms: 2, database: 'shop.db', user: '', superuser: false, can_create: false, read_only: true, ssl: false };
    await boot(page, { ...extra, pick: '/data/shop.db', createFile: '/data/new.db', test: { ...report, warnings: ['Il file o la sua cartella non sono scrivibili'] } });
    await viaMore(page, 'Datasource…');
    const d = dialog(page, 'Datasource');
    await d.getByRole('button', { name: 'Aggiungi' }).click();
    const path = d.getByLabel('File del database', { exact: true });
    await d.getByLabel('Id', { exact: true }).fill('books');
    await d.getByRole('button', { name: 'Salva' }).click();
    await expect(d.getByRole('alert')).toContainText('path mancante');
    await d.getByRole('button', { name: 'Scegli file…' }).click();
    await expect(path).toHaveValue('/data/shop.db');
    await d.getByRole('button', { name: 'Crea nuovo…' }).click();
    await expect(path).toHaveValue('/data/new.db');
    await expect(d.getByRole('button', { name: 'Test connessione' })).toHaveCount(0);
    await d.getByRole('button', { name: 'Controlla file' }).click();
    await expect(d.getByRole('status', { name: 'Esito del test' })).toHaveText('Il file si apre. SQLite 3.51.0 · 2 msIl file o la sua cartella non sono scrivibili');
    await path.fill('~/new.db');
    await d.getByRole('button', { name: 'Salva' }).click();
    await expect(d.getByRole('listitem').filter({ hasText: 'books' })).toBeVisible();
    const saved = (await calls(page)).filter((c) => c.cmd === 'ds_save').at(-1)!.args as unknown as { ds: object };
    // crates/core/tests/datasource.rs reads the same text.
    expect(saved.ds).toEqual(JSON.parse('{"id":"books","name":"","dialect":"sqlite","read_only":false,"ai_access":false,"include":[],"exclude":[],"path":"~/new.db","host":"","port":5432,"database":"","user":"","ssl":"prefer","ssh":null}'));
  });

  test('a file that is missing, or that is already there, is said', async ({ page }) => {
    await boot(page, { ...extra, createFile: '!Il file /data/shop.db esiste già: non è stato toccato', test: 'Il file /data/gone.db non esiste' });
    await viaMore(page, 'Datasource…');
    const d = dialog(page, 'Datasource');
    await d.getByRole('button', { name: 'Aggiungi' }).click();
    const path = d.getByLabel('File del database', { exact: true });
    await path.fill('/data/gone.db');
    await page.evaluate(() => { (window as unknown as { __OPEN_SCHEMA_E2E__: { pick: null } }).__OPEN_SCHEMA_E2E__.pick = null; }); // cancelled
    await d.getByRole('button', { name: 'Scegli file…' }).click();
    await expect(path).toHaveValue('/data/gone.db');
    await d.getByRole('button', { name: 'Controlla file' }).click();
    await expect(d.getByRole('status', { name: 'Esito del test' })).toHaveText('Il file /data/gone.db non esiste');
    await d.getByRole('button', { name: 'Crea nuovo…' }).click();
    await expect(d.getByRole('alert')).toContainText('esiste già');
    await expect(path).toHaveValue('/data/gone.db');
  });

  test('an environment is linked only to datasources of the dialect of the Project', async ({ page }) => {
    await boot(page, extra);
    await viaMore(page, 'Datasource…');
    const d = dialog(page, 'Datasource');
    await d.getByRole('listitem').filter({ hasText: 'Shop local' }).click();
    await expect(d.getByRole('combobox', { name: 'Ambiente' })).toBeVisible();
    await d.getByRole('button', { name: 'Gestisci ambienti…' }).click();
    await dialog(page, 'Ambienti').getByRole('combobox', { name: 'Datasource per staging' }).click();
    await expect(page.getByRole('listbox').getByRole('option')).toHaveText(['(nessuno)', 'Shop local']);
  });

  test('Sync and Apply skip the schemas, and Apply has no options', async ({ page }) => {
    await boot(page, extra);
    const way = async (name: string) => {
      await page.getByRole('button', { name: 'Sincronizza', exact: true }).click();
      await expect(dialog(page, 'Sincronizza')).not.toContainText('schema per schema');
      await dialog(page, 'Sincronizza').getByRole('button', { name }).click();
    };
    await way('Importa nel Progetto dal database');
    const sync = dialog(page, 'Sincronizza dal datasource');
    await expect(sync).toContainText('(SQLite 16.4)');
    await expect(sync.getByText('coupons').first()).toBeVisible();
    await expect(sync.locator('.schema-h')).toHaveCount(0);
    expect(await last(page, 'compare_run')).toMatchObject({ schemas: [] });
    expect((await calls(page)).some((c) => c.cmd === 'schemas_list')).toBe(false);
    await sync.getByRole('button', { name: 'Annulla' }).click();
    await way('Importa nel database dal Progetto');
    const apply = dialog(page, 'Applica al database');
    await expect(apply).toContainText('Script DDL · SQLite 16.4');
    await expect(apply.getByRole('group', { name: 'Opzioni' })).toHaveCount(0);
    await expect(apply.locator('.schema-h')).toHaveCount(0);
  });

  // The changes, the plans and the outcome of a real file: crates/sqlite/tests/app.rs.
  const cmp = { ...CMP, id: 'local', database: 'shop.db', version: '3.51.0', first: false, changes: real.changes as unknown as CompareChange[], path: '/data/prod/shop.db', size: 38_200_000, commented: 1 };
  const applying = { ...extra, compare: cmp, plans: real.plans, outcome: real.outcome };
  const toApply = async (page: Page) => {
    await page.getByRole('button', { name: 'Sincronizza', exact: true }).click();
    await dialog(page, 'Sincronizza').getByRole('button', { name: 'Importa nel database dal Progetto' }).click();
    return dialog(page, 'Applica al database');
  };

  test('Sync says once that the comments of the text are not imported', async ({ page }) => {
    await boot(page, { ...extra, compare: { ...cmp, first: true } });
    await page.getByRole('button', { name: 'Sincronizza', exact: true }).click();
    await dialog(page, 'Sincronizza').getByRole('button', { name: 'Importa nel Progetto dal database' }).click();
    const d = dialog(page, 'Sincronizza dal datasource');
    await expect(d.getByRole('note')).toContainText('Tabelle con commenti -- nel testo del database: 1.');
    await expect(d).not.toContainText('main.');
  });

  test('Apply says why a table is rebuilt, and stops at the rows to correct', async ({ page }) => {
    await boot(page, applying);
    const d = await toApply(page);
    const customer = d.getByRole('region', { name: 'customer', exact: true });
    await expect(customer.getByRole('note')).toContainText('SQLite non può cambiare in una tabella che esiste già: colonna points.');
    await expect(customer.getByRole('note')).toContainText('Righe da copiare: 3');
    await expect(customer.getByRole('note')).toContainText('spariscono dal database e restano nel backup: 2');
    // The column whose data would go is left out, the others stay.
    await expect(customer.getByLabel('Seleziona colonna phone')).not.toBeChecked();
    await expect(customer.getByLabel('Seleziona colonna points')).toBeChecked();
    await expect(d).not.toContainText('main.');
    // The rows to correct are opened, and Apply is still there afterwards.
    await expect(customer.getByRole('alert')).toContainText('2 righe di customer con NULL in email');
    const run = d.getByRole('button', { name: 'Esegui', exact: true });
    await expect(run).toBeDisabled();
    await customer.getByRole('button', { name: 'Mostra le righe' }).click();
    await expect(dialog(page, 'Dati di customer').getByLabel('Filtro', { exact: true })).toHaveValue('email IS NULL');
    expect(await last(page, 'table_read')).toMatchObject({ schema: 'main', name: 'customer', filter: 'email IS NULL' });
    await dialog(page, 'Dati di customer').getByRole('button', { name: 'Chiudi' }).last().click();
    await expect(customer.getByLabel('Seleziona colonna phone')).not.toBeChecked();
    const plans = async () => (await calls(page)).filter((c) => c.cmd === 'plan_build').length;
    const before = await plans();
    await customer.getByRole('button', { name: 'Controlla di nuovo' }).click();
    await expect.poll(plans).toBe(before + 1);
    await customer.getByLabel('Seleziona colonna email').uncheck();
    await expect(customer.getByRole('alert')).toHaveCount(0);
    await expect(run).toBeEnabled();
  });

  test('Apply loses data only when it is chosen and confirmed, with or without the backup', async ({ page }) => {
    await boot(page, applying);
    const d = await toApply(page);
    await d.getByLabel('Seleziona colonna email').uncheck();
    await d.getByLabel('Seleziona colonna phone').check();
    await expect(d.locator('.banner-red')).toContainText('customer · Senza le colonne phone: i loro dati si perdono — Elimina i dati di 2 righe');
    const run = d.getByRole('button', { name: 'Esegui', exact: true });
    await expect(run).toBeDisabled();
    await d.getByLabel('Confermo le operazioni distruttive').check();
    await expect(run).toBeEnabled();
    await expect(d).toContainText('/data/prod/shop.backup-….db · 38 MB');
    await d.getByLabel('Backup del database prima di iniziare').uncheck();
    await expect(d).toContainText('Nessun backup');
    await expect(d.getByRole('note')).toContainText('Commenti -- che spariscono dal database: 2');
    await expect(d.getByRole('note')).not.toContainText('backup');
    expect((await last(page, 'plan_build'))?.options).toMatchObject({ backup: false });
  });

  test('Apply: a file in use changes nothing and can be tried again, then each table has its row', async ({ page }) => {
    await boot(page, { ...applying, compare: { ...cmp, protected: true }, refusals: ['Il file /data/prod/shop.db è in uso da un altro programma: non è stato modificato niente'] });
    const d = await toApply(page);
    await d.getByLabel('Seleziona colonna email').uncheck();
    await expect(d).toContainText('/data/prod/shop.db');
    const run = d.getByRole('button', { name: 'Esegui', exact: true });
    await expect(run).toBeDisabled();
    await d.getByLabel('Digita shop.db per confermare').fill('shop.db');
    await run.click();
    await expect(d.getByRole('alert')).toContainText('è in uso da un altro programma');
    await expect(run).toBeEnabled();
    await run.click();
    const o = dialog(page, 'Script applicato a shop.db');
    await expect(o).toContainText('Completato in 1,9 s');
    await expect(o.locator('.out-row')).toHaveText(['Eseguitaordermodifiche: 1 · 1 ms', 'Eseguitacustomerricostruitamodifiche: 1 · 3 righe · 6 ms', 'Eseguitacouponmodifiche: 1 · 1 ms', /^SuperataStesso numero di righe in customer/]);
    await expect(o).toContainText('Backup: /data/shop.backup-2026-12-30-101500.db');
  });

  test('Apply: a verification that fails undoes everything and says why', async ({ page }) => {
    const steps = real.outcome.steps.map((s) => ({ ...s, status: s.phase === 'inside' ? 'RolledBack' : s.status }));
    const verifications = [{ ...real.outcome.verifications[0], status: 'Failed', error: 'Righe di differenza in customer: 1' }];
    await boot(page, { ...applying, outcome: { ...real.outcome, ok: false, steps, verifications } });
    const d = await toApply(page);
    await d.getByLabel('Seleziona colonna email').uncheck();
    await d.getByRole('button', { name: 'Esegui', exact: true }).click();
    const o = dialog(page, 'Esecuzione non riuscita su shop.db');
    await expect(o).toContainText('Tutto è stato annullato: il database è com’era prima.');
    await expect(o.locator('.out-row[data-status="RolledBack"]')).toHaveCount(3);
    await expect(o.getByRole('region', { name: 'Verifiche' }).getByRole('alert')).toHaveText('Righe di differenza in customer: 1');
  });
});
