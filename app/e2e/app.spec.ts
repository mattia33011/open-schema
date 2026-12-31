import { expect, test, type Page } from '@playwright/test';
import { newDiagramMenu, viaExport, viaMore, viaSync } from './menus';
import type { ProjectView, Table } from '../src/api/bindings';
import { bigView } from './perf-data';
import { POSTGRES, SQLITE } from '../src/e2e/dialects';

const col = (name: string, data_type: string, not_null = false) => ({ name, data_type, not_null, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] });
const customer: Table = {
  name: { schema: 'public', name: 'customer' },
  columns: [col('id', 'bigint', true), col('email', 'text', true)],
  constraints: [{ name: 'customer_pkey', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }],
  foreign_keys: [], indexes: [], comment: 'Clienti', owner: null, annotations: [],
};
const orders: Table = {
  name: { schema: 'store', name: 'orders' },
  columns: [col('id', 'bigint', true), col('customer_id', 'bigint')],
  constraints: [{ name: 'orders_pkey', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }],
  foreign_keys: [{ name: 'orders_customer_id_fkey', columns: ['customer_id'], ref_table: customer.name, ref_columns: ['id'], on_delete: 'Cascade', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] }],
  indexes: [], comment: null, owner: null, annotations: [],
};
const VIEW: ProjectView = {
  root: '/tmp/progetto', name: 'progetto', tables: [customer, orders],
  objects: [{ kind: 'view', name: { schema: 'store', name: 'v_totals' }, file: 'schema/store/views/v_totals.sql' }],
  diagrams: {}, issues: [{ severity: 'Warning', code: 'orphan-entity', message: 'public.gone non esiste più', file: 'diagrams/main.yaml', line: null, object: null, fix: null }],
  can_undo: false, can_redo: false,
};

type Call = { cmd: string; args: { ops?: { op: string }[]; key?: string | null } };

async function boot(page: Page, extra: Record<string, unknown> = {}) {
  await page.addInitScript((state) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = state; }, { view: VIEW, calls: [], ...extra });
  await page.goto('/');
}
const calls = (page: Page) => page.evaluate(() => (window as unknown as { __OPEN_SCHEMA_E2E__: { calls: Call[] } }).__OPEN_SCHEMA_E2E__.calls);
const ops = async (page: Page) => (await calls(page)).filter((c) => c.cmd === 'model_apply').flatMap((c) => c.args.ops ?? []);

/** Picks an option of one of the app's drop-down lists (they replace native <select>). */
async function choose(page: Page, list: ReturnType<Page['getByRole']>, option: string) {
  await list.click();
  await page.getByRole('listbox').getByRole('option', { name: option, exact: true }).click();
}

/** Clicks empty canvas, away from nodes and panels. */
const pane = (page: Page) => page.locator('.react-flow__pane').click({ position: { x: 600, y: 20 } });

async function openProject(page: Page) {
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
}

test('opens a project and shows tables, objects and issues', async ({ page }) => {
  await boot(page);
  await expect(page.getByText('Nessun Progetto aperto').first()).toBeVisible();
  await openProject(page);
  await expect(page.getByRole('button', { name: 'customer' })).toBeVisible();
  await expect(page.getByText('1 avviso')).toBeVisible();
  await expect(page.getByText('2 tabelle · 1 relazioni · 1 altri oggetti')).toBeVisible();
  await page.getByRole('button', { name: /^store/ }).first().click({ trial: true });
});

test('a cancelled folder picker does nothing', async ({ page }) => {
  await boot(page, { pick: null });
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.getByText('Nessun Progetto aperto').first()).toBeVisible();
  expect((await calls(page)).map((c) => c.cmd).filter((c) => !c.startsWith('plugin:app') && c !== 'update_check' && c !== 'set_language' && c !== 'dialects')).toEqual(['plugin:dialog|open']);
});

test('inspector edits become core operations', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'customer' }).click();
  const name = page.getByLabel('Nome tabella');
  await name.fill('client');
  await name.press('Enter');
  await page.getByLabel('Tipo email').fill('varchar(254)');
  await page.getByLabel('Tipo email').press('Enter');
  await page.getByLabel('Not null email').click(); // controlled: the mock does not echo AlterColumn
  await page.getByRole('button', { name: 'Aggiungi' }).first().click();
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toEqual(['RenameTable', 'AlterColumn', 'AlterColumn', 'AddColumn']);
  const all = await calls(page);
  expect(all.find((c) => c.args.ops?.[0].op === 'RenameTable')!.args.ops![0]).toMatchObject({ table: { schema: 'public', name: 'customer' }, new_name: { schema: 'public', name: 'client' } });
});

test('invalid names are rejected before reaching the core', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'customer' }).click();
  await page.getByLabel('Nome colonna email').fill('id');
  await page.getByLabel('Nome colonna email').press('Enter');
  await expect(page.getByRole('alert').filter({ hasText: 'Nome già usato' })).toBeVisible();
  expect(await ops(page)).toEqual([]);
});

test('N adds a table, Ctrl+Z undoes, errors from the core are shown', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await pane(page);
  await page.keyboard.press('n');
  await expect(page.locator('.tnode')).toHaveCount(3);
  await expect(page.getByLabel('Nome tabella')).toHaveValue('nuova_tabella');
  // The first save of the main diagram keeps the existing tables where they were shown.
  expect((await ops(page)).map((o) => o.op)).toEqual(['CreateTable', 'CreateDiagram', 'AddEntities', 'AddEntities']);

  await pane(page);
  await page.keyboard.press('Control+z');
  await expect.poll(async () => (await calls(page)).some((c) => c.cmd === 'model_undo')).toBe(true);

  await page.evaluate(() => { (window as unknown as { __OPEN_SCHEMA_E2E__: { failNext: string } }).__OPEN_SCHEMA_E2E__.failNext = 'La tabella public.customer esiste già'; });
  await page.getByRole('button', { name: 'customer' }).click();
  await page.getByLabel('Commento tabella').fill('x');
  await page.getByLabel('Commento tabella').press('Enter');
  await expect(page.locator('.statusbar').getByText('La tabella public.customer esiste già')).toBeVisible();
});

test('a relationship to a composite primary key asks for one column for each column of the key', async ({ page }) => {
  const table = (name: string, cols: string[], pk: string[]): Table => ({
    name: { schema: 'public', name }, columns: cols.map((c) => col(c, 'bigint', true)),
    constraints: [{ name: `${name}_pkey`, kind: { PrimaryKey: { columns: pk } }, annotations: [] }],
    foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [],
  });
  const tables = [table('price', ['product', 'valid_from'], ['product', 'valid_from']), table('sale', ['id', 'product', 'sold_on'], ['id'])];
  await boot(page, { view: { ...VIEW, tables, objects: [], issues: [] } });
  await openProject(page);
  await page.getByRole('button', { name: 'sale' }).click();
  const relations = page.getByRole('region', { name: 'Relazioni' });
  await relations.getByRole('button', { name: 'Aggiungi relazione' }).click();
  await expect(relations.getByRole('combobox', { name: 'Tabella riferita' })).toHaveText('public.price.(product, valid_from)');
  // The column with the name of the key's one is proposed; the other is for the user to choose.
  await expect(relations.getByRole('combobox', { name: 'Colonna per product' })).toHaveText('product');
  const add = relations.getByRole('button', { name: 'Aggiungi', exact: true });
  await expect(add).toBeDisabled();
  await expect(relations).toContainText('Scegli una colonna diversa per ogni colonna della chiave.');
  await choose(page, relations.getByRole('combobox', { name: 'Colonna per valid_from' }), 'product');
  await expect(add).toBeDisabled(); // the same column twice
  await choose(page, relations.getByRole('combobox', { name: 'Colonna per valid_from' }), 'sold_on');
  await add.click();
  await expect.poll(async () => await ops(page)).toMatchObject([{ op: 'AddForeignKey', foreign_key: { name: 'sale_product_sold_on_fkey', columns: ['product', 'sold_on'], ref_columns: ['product', 'valid_from'] } }]);
});

test('a relationship to a single-column primary key takes one column', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'customer' }).click();
  const relations = page.getByRole('region', { name: 'Relazioni' });
  await relations.getByRole('button', { name: 'Aggiungi relazione' }).click();
  await relations.getByRole('button', { name: 'Aggiungi', exact: true }).click();
  await expect.poll(async () => await ops(page)).toMatchObject([{ op: 'AddForeignKey', foreign_key: { name: 'customer_email_fkey', columns: ['email'], ref_columns: ['id'] } }]);
});

test('a table in a schema with a dot in its name is the one that changes', async ({ page }) => {
  const name = { schema: 'a.b', name: 'customer' };
  await boot(page, { view: { ...VIEW, tables: [{ ...customer, name }, { ...orders, foreign_keys: [] }] } });
  await openProject(page);
  await page.getByRole('button', { name: 'customer' }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c.cmd === 'object_usages').map((c) => (c.args as { table?: unknown }).table)).toContainEqual(name);
  await page.keyboard.press('Delete');
  await page.getByRole('button', { name: 'Elimina tabella' }).click();
  await expect.poll(() => ops(page)).toEqual([expect.objectContaining({ op: 'DropTable', table: name })]);
});

test('deleting a table asks first and lists the FKs that go with it', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'customer' }).click();
  await page.keyboard.press('Delete');
  await expect(page.getByRole('dialog')).toContainText('store.orders');
  await page.getByRole('button', { name: 'Elimina tabella' }).click();
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toEqual(['DropTable']);
});

test('full DDL opens in a dialog', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await viaSync(page, 'DDL completo');
  await expect(page.getByRole('dialog')).toContainText('CREATE TABLE public.customer');
  await page.getByRole('button', { name: 'Chiudi' }).last().click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('a DbSchema model is imported into a new Project and the report is shown', async ({ page }) => {
  await boot(page, {
    imported: {
      report: [
        { level: 'info', object: 'pg_catalog', message: 'schema di sistema escluso' },
        { level: 'lost', object: 'store.product p', message: 'indice PARTITION non convertibile in Postgres' },
      ],
      issues: [],
    },
  });
  await page.getByRole('button', { name: /Importa da DbSchema/ }).click();
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Import completato');
  await expect(dialog).toContainText('1 non convertiti · 0 approssimati · 1 informazioni');
  const lines = dialog.getByRole('list', { name: 'Report di import' }).getByRole('listitem');
  await expect(lines.first()).toContainText('Non convertito');
  await expect(lines.first()).toContainText('PARTITION');
  await expect(page.locator('.tnode')).toHaveCount(2);
  const c = await calls(page);
  expect(c.find((x) => x.cmd === 'import_dbs')?.args).toEqual({ file: '/tmp/progetto', path: '/tmp/progetto' });
  expect(c.find((x) => x.cmd === 'project_open')?.args).toEqual({ path: '/tmp/progetto' });
  await dialog.getByRole('button', { name: 'Chiudi' }).last().click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
});

test('a failed import keeps the start screen and says why', async ({ page }) => {
  await boot(page);
  await page.getByRole('button', { name: /Importa da DbSchema/ }).click();
  await expect(page.getByRole('alert')).toContainText('import non previsto');
  expect((await calls(page)).some((x) => x.cmd === 'project_open')).toBe(false);
});

test('cancelling the file choice imports nothing', async ({ page }) => {
  await boot(page, { pick: null });
  await page.getByRole('button', { name: /Importa da DbSchema/ }).click();
  expect((await calls(page)).some((x) => x.cmd === 'import_dbs')).toBe(false);
});

const CONVERSION = {
  dialect: 'mysql',
  statements: [
    { line: 1, end_line: 1, postgres: 'CREATE TABLE public.customer (\n  id bigint\n);', level: 'info', notes: [], alternatives: [] },
    { line: 2, end_line: 4, postgres: 'CREATE TABLE public.audit (\n  id bigint\n);', level: 'lost', notes: [{ level: 'lost', message: 'FULLTEXT ft non esiste in Postgres' }],
      alternatives: [{ message: 'Indice GIN su to_tsvector al posto di FULLTEXT ft', sql: 'CREATE INDEX ft ON public.audit USING gin (to_tsvector(\'simple\', coalesce(id::text, \'\')));' }] },
  ],
  tables: [customer, { ...customer, name: { schema: 'public', name: 'audit' }, comment: null }],
};
const DDL = 'CREATE TABLE `customer` (id bigint);\nCREATE TABLE `audit` (\n id bigint,\n FULLTEXT KEY ft (id));';
type ApplyCall = { cmd: string; args: { sql: string; resolutions: Record<string, string>; placement: { diagram: string; x: number; y: number } } };
const applyCall = async (page: Page) => (await calls(page) as unknown as ApplyCall[]).find((c) => c.cmd === 'import_apply')?.args;

test('DDL pasted on the canvas shows ghost tables, conflicts and alternatives, then imports there', async ({ page }) => {
  await boot(page, { conversion: CONVERSION });
  await openProject(page);
  await page.mouse.move(600, 400);
  await page.evaluate((text) => {
    const e = new ClipboardEvent('paste', { clipboardData: new DataTransfer(), bubbles: true });
    e.clipboardData!.setData('text/plain', text);
    document.body.dispatchEvent(e);
  }, DDL);
  const panel = page.getByRole('complementary', { name: 'Import DDL' });
  await expect(panel).toContainText('2 tabelle pronte');
  await expect(panel.getByLabel('Riepilogo conversione')).toContainText('1 ok');
  await expect(page.locator('.tnode.ghost')).toHaveCount(2);
  await expect(page.locator('.tnode.ghost.conflict')).toHaveCount(1);
  await choose(page, panel.getByRole('combobox', { name: 'Conflitto public.customer' }), 'Salta');
  await expect(page.locator('.tnode.ghost')).toHaveCount(1);
  await panel.getByRole('checkbox', { name: /GIN/ }).check();
  await panel.getByRole('button', { name: 'Importa qui' }).click();
  await expect(panel).toHaveCount(0);
  const args = await applyCall(page);
  expect(args?.resolutions).toEqual({ 'public.customer': 'skip' });
  expect(args?.sql).toContain('USING gin');
  expect(args?.placement.diagram).toBe('diagrams/main.yaml');
  await expect(page.locator('.tnode:not(.ghost)')).toHaveCount(3);
  const convert = (await calls(page)).find((c) => c.cmd === 'import_convert');
  expect(convert?.args).toEqual({ sql: DDL, dialect: null, schema: 'public', style: { lowercase: true, snake_case: true } });
});

test('pasting text that is not DDL does nothing; Escape drops a pending import', async ({ page }) => {
  await boot(page, { conversion: CONVERSION });
  await openProject(page);
  const paste = (text: string) => page.evaluate((t) => {
    const e = new ClipboardEvent('paste', { clipboardData: new DataTransfer(), bubbles: true });
    e.clipboardData!.setData('text/plain', t);
    document.body.dispatchEvent(e);
  }, text);
  await paste('just some words');
  expect((await calls(page)).some((c) => c.cmd === 'import_convert')).toBe(false);
  await paste(DDL);
  await expect(page.locator('.tnode.ghost')).toHaveCount(2);
  await page.keyboard.press('Escape');
  await expect(page.locator('.tnode.ghost')).toHaveCount(0);
  await expect(page.getByRole('complementary', { name: 'Import DDL' })).toHaveCount(0);
});

test('a .sql file dropped on the canvas is converted at the drop point', async ({ page }) => {
  await boot(page, { conversion: CONVERSION });
  await openProject(page);
  await page.evaluate((text) => {
    const dt = new DataTransfer();
    dt.items.add(new File([text], 'dump.sql', { type: 'text/plain' }));
    const target = document.querySelector('.canvas')!;
    for (const type of ['dragover', 'drop']) target.dispatchEvent(new DragEvent(type, { dataTransfer: dt, bubbles: true, cancelable: true, clientX: 500, clientY: 300 }));
  }, DDL);
  await expect(page.locator('.tnode.ghost')).toHaveCount(2);
  const convert = (await calls(page)).find((c) => c.cmd === 'import_convert');
  expect((convert?.args as { sql: string }).sql).toBe(DDL);
});

test('the Importa dialog converts side by side and imports next to the diagram', async ({ page }) => {
  await boot(page, { conversion: CONVERSION });
  await openProject(page);
  await viaMore(page, 'Importa DDL…');
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('button', { name: 'Importa', exact: true })).toBeDisabled();
  await dialog.getByLabel('Sorgente').fill(DDL);
  const result = dialog.getByRole('list', { name: 'Risultato PostgreSQL' });
  await expect(result.getByRole('button')).toHaveCount(2);
  await result.getByRole('button').nth(1).click();
  await expect(dialog.getByLabel('Dettaglio conversione')).toContainText('FULLTEXT ft');
  await expect(dialog.getByLabel('Dettaglio conversione')).not.toContainText('righe 1–1');
  await choose(page, dialog.getByRole('combobox', { name: 'Dialetto' }), 'SQL Server');
  await expect.poll(async () => (await calls(page)).filter((c) => c.cmd === 'import_convert').map((c) => (c.args as { dialect: string | null }).dialect)).toContain('mssql');
  await dialog.getByRole('button', { name: 'Importa', exact: true }).click();
  await expect(page.getByRole('dialog')).toHaveCount(0);
  const args = await applyCall(page);
  expect(args?.resolutions).toEqual({ 'public.customer': 'rename' });
  expect(args?.placement.x).toBeGreaterThan(0);
});


test('name style options are sent with the conversion and remembered', async ({ page }) => {
  await boot(page, { conversion: CONVERSION });
  await openProject(page);
  await viaMore(page, 'Importa DDL…');
  const dialog = page.getByRole('dialog');
  await dialog.getByLabel('Sorgente').fill(DDL);
  await expect(dialog.getByRole('list', { name: 'Risultato PostgreSQL' }).getByRole('button')).toHaveCount(2);
  const styles = async () => (await calls(page)).filter((c) => c.cmd === 'import_convert').map((c) => (c.args as { style: unknown }).style);
  expect((await styles()).at(-1)).toEqual({ lowercase: true, snake_case: true });
  await dialog.getByRole('checkbox', { name: 'snake_case' }).uncheck();
  await expect.poll(async () => (await styles()).at(-1)).toEqual({ lowercase: true, snake_case: false });
  await dialog.getByRole('checkbox', { name: 'Nomi in minuscolo' }).uncheck();
  await expect.poll(async () => (await styles()).at(-1)).toEqual({ lowercase: false, snake_case: false });
  expect(await page.evaluate(() => localStorage.getItem('importNameStyle'))).toBe('{"lowercase":false,"snake_case":false}');
});

test('Importa waits for the conversion of the latest text, and objects already there are reported', async ({ page }) => {
  await boot(page, { conversion: CONVERSION, skipped: ['view public.recent'] });
  await openProject(page);
  await viaMore(page, 'Importa DDL…');
  const dialog = page.getByRole('dialog');
  const go = dialog.getByRole('button', { name: 'Importa', exact: true });
  await dialog.getByLabel('Sorgente').fill(DDL);
  await expect(go).toBeEnabled();
  await dialog.getByLabel('Sorgente').fill(`${DDL}\n-- edit`);
  await expect(go).toBeDisabled(); // the shown result is for the previous text
  await expect(go).toBeEnabled();
  await go.click();
  await expect(page.getByRole('status')).toContainText('Già nel Progetto, non importati: view public.recent');
});

test('a paste while the Importa dialog is open does not start a canvas import', async ({ page }) => {
  await boot(page, { conversion: CONVERSION });
  await openProject(page);
  await viaMore(page, 'Importa DDL…');
  await page.evaluate((text) => {
    const e = new ClipboardEvent('paste', { clipboardData: new DataTransfer(), bubbles: true });
    e.clipboardData!.setData('text/plain', text);
    document.body.dispatchEvent(e);
  }, DDL);
  await expect(page.getByRole('dialog')).toBeVisible();
  await expect(page.locator('.tnode.ghost')).toHaveCount(0);
});

test('diagrams: create, switch, add a table, rename, delete; "Tutte le tabelle" shows everything', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const nav = page.getByRole('navigation', { name: 'Diagrammi' });
  await expect(nav.getByRole('button', { name: 'Tutte le tabelle' })).toHaveAttribute('aria-current', 'true');
  await newDiagramMenu(page);
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('Vendite');
  await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  await expect(nav.getByRole('button', { name: 'Vendite', exact: true })).toHaveAttribute('aria-current', 'true');
  await expect(page.locator('.tnode')).toHaveCount(0); // a new diagram starts empty
  await page.getByRole('button', { name: /Tabella$/ }).click(); // a table created here lands here
  await expect(page.locator('.tnode')).toHaveCount(1);
  const c = await calls(page);
  const created = c.filter((x) => x.cmd === 'model_apply').map((x) => (x.args as { ops: { op: string; path?: string }[] }).ops);
  expect(created[0]).toEqual([{ kind: 'Diagram', op: 'CreateDiagram', path: 'diagrams/vendite.yaml', name: 'Vendite' }]);
  expect(created[1].some((o) => o.op === 'AddEntities' && o.path === 'diagrams/vendite.yaml')).toBe(true);
  // A name already used is refused.
  await newDiagramMenu(page);
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('vendite');
  await expect(page.getByRole('dialog').getByRole('alert')).toContainText('Esiste già');
  await page.keyboard.press('Escape');
  await nav.getByRole('button', { name: 'Rinomina Vendite' }).click();
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('Ordini');
  await page.getByRole('dialog').getByRole('button', { name: 'Salva' }).click();
  await expect(nav.getByRole('button', { name: 'Ordini', exact: true })).toBeVisible();
  await nav.getByRole('button', { name: 'Elimina Ordini' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Elimina diagramma' }).click();
  await expect(nav.getByRole('button', { name: 'Ordini', exact: true })).toHaveCount(0);
  await expect(nav.getByRole('button', { name: 'Tutte le tabelle' })).toHaveAttribute('aria-current', 'true');
  await expect(page.locator('.tnode')).toHaveCount(3);
});

test('two relations with the same name leave no lines behind when the diagram changes', async ({ page }) => {
  const table = (name: string, fks: [string, string, string][]): Table => ({
    ...customer, name: { schema: 'public', name }, comment: null, columns: [col('id', 'bigint', true), ...fks.map(([, c]) => col(c, 'bigint'))],
    foreign_keys: fks.map(([fk, c, to]) => ({ ...orders.foreign_keys[0], name: fk, columns: [c], ref_table: { schema: 'public', name: to } })),
  });
  const tables = [table('a', []), table('b', [['same', 'x', 'a'], ['same', 'y', 'a']]), table('c', [['c_fk', 'x', 'b']])];
  const diagram = (name: string, at: Record<string, [number, number]>) => ({ diagram: name, show: 'columns' as const, entities: Object.entries(at).map(([t, [x, y]]) => ({ ref: `public.${t}`, x, y })), areas: [], notes: [] });
  await boot(page, { view: { ...VIEW, tables, objects: [], issues: [], diagrams: {
    'diagrams/one.yaml': diagram('One', { a: [0, 0], b: [400, 100], c: [0, 300] }), 'diagrams/two.yaml': diagram('Two', { b: [100, 400], c: [500, 100] }),
  } } });
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  const nav = page.getByRole('navigation', { name: 'Diagrammi' });
  for (const [name, relations] of [['One', 3], ['Two', 1], ['One', 3], ['Two', 1]] as const) {
    await nav.getByRole('button', { name, exact: true }).click();
    await expect(page.locator('.tnode')).toHaveCount(name === 'One' ? 3 : 2);
    await expect(page.locator('.react-flow__edge')).toHaveCount(relations);
  }
});

test('notes, areas and the show mode on a diagram', async ({ page }) => {
  await boot(page);
  await openProject(page);
  // Show mode: names only hides the columns.
  const show = async (mode: string) => { await page.getByRole('button', { name: 'Vista', exact: true }).click(); await page.getByRole('menuitemradio', { name: mode }).click(); };
  await show('Solo nomi');
  await expect(page.locator('.tnode .trow')).toHaveCount(0);
  await show('Solo chiavi');
  await expect(page.locator('.tnode').first().locator('.trow')).toHaveCount(1);
  await show('Colonne');
  // A note: add, edit by double click, delete.
  await page.getByRole('button', { name: 'Nota' }).click();
  await expect(page.locator('.note')).toHaveCount(1);
  await page.locator('.note').dblclick();
  await page.getByLabel('Testo della nota').fill('Da rivedere');
  await page.getByLabel('Testo della nota').press('Control+Enter');
  await expect(page.locator('.note')).toContainText('Da rivedere');
  await page.locator('.note').hover();
  await page.getByRole('button', { name: 'Elimina nota' }).click();
  await expect(page.locator('.note')).toHaveCount(0);
  // An area from two tables picked with shift-click.
  await page.locator('.tnode').nth(0).click({ modifiers: ['Shift'] });
  await page.locator('.tnode').nth(1).click({ modifiers: ['Shift'] });
  await page.getByRole('button', { name: /Crea area \(2\)/ }).click();
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('Vendite');
  await page.getByRole('dialog').getByRole('button', { name: 'OK' }).click();
  await expect(page.locator('.area')).toHaveCount(1);
  await page.getByRole('button', { name: 'Area Vendite' }).click();
  await page.getByRole('menuitem', { name: 'Elimina area' }).click();
  await expect(page.locator('.area')).toHaveCount(0);
  // The main diagram did not exist: the first change created it.
  const first = (await calls(page)).find((c) => c.cmd === 'model_apply');
  expect((first?.args as { ops: { op: string }[] }).ops[0].op).toBe('CreateDiagram');
});


test('Ctrl+K jumps to a table; Disponi lays out in one step', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.keyboard.press('Control+k');
  await page.getByLabel('Cerca tabelle e colonne').fill('ord');
  await expect(page.getByRole('option')).toHaveCount(1);
  await page.keyboard.press('Enter');
  await expect(page.getByRole('dialog')).toHaveCount(0);
  await expect(page.locator('.tnode.sel')).toContainText('orders');
  await page.getByRole('button', { name: 'Disponi' }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c.cmd === 'model_apply').length).toBe(1);
  const ops = (await calls(page)).find((c) => c.cmd === 'model_apply')!.args.ops!.map((o) => o.op);
  expect(ops).toEqual(['CreateDiagram', 'AddEntities']);
});

test('dragging a column onto a key column makes a foreign key; a non-unique target is refused', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const handle = (table: string, id: string) => page.locator('.react-flow__node', { hasText: table }).locator(`[data-handleid="${id}"]`);
  const drag = async (from: ReturnType<typeof handle>, to: ReturnType<typeof handle>) => {
    await from.locator('..').hover();
    const a = (await from.boundingBox())!, b = (await to.boundingBox())!;
    await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
    await page.mouse.down();
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2, { steps: 8 });
    await page.mouse.up();
    // The Cardinality is picked at the drop: Enter = N:1.
    await expect(page.getByRole('menu', { name: 'Tipo di relazione' })).toBeVisible();
    await page.keyboard.press('Enter');
  };
  await drag(handle('customer', 'email-rs'), handle('orders', 'id-l'));
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toContain('AddForeignKey');
  const fk = (await calls(page)).flatMap((c) => c.args.ops ?? []).find((o) => o.op === 'AddForeignKey') as unknown as { table: { name: string }; foreign_key: { columns: string[]; ref_columns: string[] } };
  expect([fk.table.name, fk.foreign_key.columns, fk.foreign_key.ref_columns]).toEqual(['customer', ['email'], ['id']]);
  await drag(handle('customer', 'email-rs'), handle('orders', 'customer_id-l'));
  await expect(page.getByRole('alert')).toContainText('non è chiave primaria');
});

test('the diagram exports as PNG and SVG where the user chooses', async ({ page }) => {
  await boot(page);
  await openProject(page);
  for (const [item, ext] of [['Immagine PNG', 'png'], ['Immagine SVG', 'svg']] as const) {
    await viaExport(page, item);
    await expect(page.getByRole('status')).toContainText(`/tmp/export.${ext}`);
  }
  const exports = (await calls(page)).filter((c) => c.cmd === 'export_diagram').map((c) => c.args as unknown as { name: string; pngBase64: string | null; svg: string | null });
  expect(exports[0].pngBase64).toMatch(/^data:image\/png;base64,/);
  expect(exports[1].svg).toContain('<svg');
  expect(exports[1].svg).toContain('customer');
});

test('the diagram exports as a real PDF and as an HTML page of that diagram', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await viaExport(page, 'Documento PDF');
  await expect(page.getByRole('status')).toContainText('/tmp/export.pdf');
  const pdf = (await calls(page)).filter((c) => c.cmd === 'export_diagram').at(-1)!.args as unknown as { pdfBase64: string; pngBase64: string | null };
  const bytes = Buffer.from(pdf.pdfBase64, 'base64');
  expect(bytes.subarray(0, 5).toString()).toBe('%PDF-');
  expect(bytes.subarray(-6).toString()).toContain('%%EOF');
  expect(bytes.includes(Buffer.from('/DCTDecode'))).toBe(true);
  expect(pdf.pngBase64).toBeNull();

  await viaExport(page, 'Pagina HTML esplorabile');
  await expect(page.getByRole('status')).toContainText('/tmp/export.html');
  expect((await calls(page)).find((c) => c.cmd === 'diagram_html_export')?.args).toEqual({ diagram: 'diagrams/main.yaml', name: 'tutte-le-tabelle' });

  // The same menu carries the Project-wide exports.
  await viaExport(page, 'Documentazione HTML');
  expect((await calls(page)).some((c) => c.cmd === 'docs_export')).toBe(true);
  await viaExport(page, 'DDL completo');
  await expect(page.getByRole('dialog', { name: 'DDL completo' })).toBeVisible();
});



const ISSUES = [
  { severity: 'Error', code: 'unknown-type', message: 'datetime non è un tipo PostgreSQL: usa timestamptz', file: null, line: null, object: 'public.customer.email', fix: 'timestamptz' },
  { severity: 'Warning', code: 'no-primary-key', message: 'Tabella senza chiave primaria', file: null, line: null, object: 'public.customer', fix: null },
];

test('the inspector shows problems with fixes, usages, and asks before a rename that leaves views behind', async ({ page }) => {
  await boot(page, { view: { ...VIEW, issues: ISSUES }, usages: [{ kind: 'view', object: 'store.v_totals', detail: '', exact: true }, { kind: 'fk-in', object: 'store.orders', detail: 'orders_customer_id_fkey', exact: true }] });
  await openProject(page);
  // The table with an error has its sign in the list, the others do not.
  await expect(page.getByRole('button', { name: 'orders', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'customer Errori', exact: true }).click();
  const problems = page.getByRole('region', { name: 'Problemi' });
  await expect(problems).toContainText('datetime non è un tipo PostgreSQL');
  await problems.getByRole('button', { name: 'Usa timestamptz' }).click();
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toContain('AlterColumn');
  const alter = (await calls(page)).flatMap((c) => c.args.ops ?? []).find((o) => o.op === 'AlterColumn') as unknown as { column: string; update: { data_type: string } };
  expect([alter.column, alter.update.data_type]).toEqual(['email', 'timestamptz']);
  await problems.getByRole('button', { name: 'Ignora' }).click();
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toContain('SetAnnotations');
  const ann = (await calls(page)).flatMap((c) => c.args.ops ?? []).find((o) => o.op === 'SetAnnotations') as unknown as { column: string | null; annotations: { raw: string }[] };
  expect([ann.column, ann.annotations.map((a) => a.raw)]).toEqual([null, ['@lint-ignore no-primary-key']]);

  const used = page.getByRole('region', { name: 'Usato da' });
  await used.getByRole('button', { name: /^Usato da/ }).click();
  await expect(used).toContainText('store.v_totals');
  await expect(used).toContainText('Chiave esterna da');

  await page.getByLabel('Nome tabella').fill('client');
  await page.getByLabel('Nome tabella').press('Enter');
  const dialog = page.getByRole('dialog');
  await expect(dialog).toContainText('Da aggiornare a mano: store.v_totals');
  expect((await ops(page)).map((o) => o.op)).not.toContain('RenameTable'); // nothing happens before the answer
  await dialog.getByRole('button', { name: 'Rinomina' }).click();
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toContain('RenameTable');
});

test('the table panel is short: details open on demand, stay open for the next table, and the panel closes', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  const panel = page.locator('.inspector');
  for (const name of ['Vincoli', 'Indici', 'Annotazioni', 'Usato da']) await expect(panel.getByRole('region', { name }).getByRole('button')).toHaveAttribute('aria-expanded', 'false');
  // Default, identity and delete of a column are one click away.
  await expect(panel.getByLabel('Default email')).toHaveCount(0);
  await panel.getByRole('button', { name: 'Altro su email' }).click();
  await panel.getByLabel('Default email').fill("'x'");
  await panel.getByLabel('Default email').press('Enter');
  await expect.poll(async () => (await ops(page)).at(-1)).toMatchObject({ op: 'AlterColumn', column: 'email', update: { default: { kind: 'Set', value: "'x'" } } });
  await panel.getByLabel('Identity email').click();
  await expect.poll(async () => (await ops(page)).at(-1)).toMatchObject({ update: { identity: { kind: 'Set', value: 'ByDefault' } } });
  await panel.getByRole('button', { name: 'Elimina colonna email' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toMatchObject({ op: 'DropColumn', column: 'email' });
  // An open section is still open on another table.
  await panel.getByRole('button', { name: /^Vincoli/ }).click();
  await expect(panel).toContainText('customer_pkey');
  await page.getByRole('button', { name: 'orders', exact: true }).click();
  await expect(panel).toContainText('orders_pkey');
  await panel.getByRole('button', { name: 'Chiudi pannello' }).click();
  await expect(panel).toHaveCount(0);
});

test('annotations of a table and of a column are edited from the inspector', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  const box = page.getByRole('region', { name: 'Annotazioni' });
  await box.getByRole('button', { name: /^Annotazioni/ }).click();
  await choose(page, box.getByRole('combobox', { name: 'Annotazioni di' }), 'colonna email');
  await box.getByLabel('Nuova annotazione').fill('@flag red Verificare');
  await box.getByRole('button', { name: 'Aggiungi' }).click();
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toContain('SetAnnotations');
  const ann = (await calls(page)).flatMap((c) => c.args.ops ?? []).find((o) => o.op === 'SetAnnotations') as unknown as { column: string | null; annotations: { raw: string }[] };
  expect([ann.column, ann.annotations.map((a) => a.raw)]).toEqual(['email', ['@flag red Verificare']]);
  await box.getByLabel('Nuova annotazione').fill('no at sign');
  await expect(box.getByRole('button', { name: 'Aggiungi' })).toBeDisabled();
});

test('a table joins a diagram, shows only some columns, and leaves it', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await newDiagramMenu(page);
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('Clienti');
  await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  const region = page.getByRole('region', { name: 'Nel diagramma' });
  await region.getByRole('button', { name: 'Aggiungi al diagramma' }).click();
  await expect(page.locator('.tnode')).toHaveCount(1);
  await region.getByRole('button', { name: /^Nel diagramma/ }).click();
  await region.getByRole('checkbox', { name: 'email' }).uncheck();
  await expect(page.locator('.tnode .trow')).toHaveCount(1);
  await region.getByRole('button', { name: 'Tutte' }).click();
  await expect(page.locator('.tnode .trow')).toHaveCount(2);
  await region.getByRole('button', { name: 'Togli dal diagramma' }).click();
  await expect(page.locator('.tnode')).toHaveCount(0);
});

test('Documentazione: index with coverage and filter, pages with editable comments and links', async ({ page }) => {
  await boot(page, { usages: [{ kind: 'view', object: 'store.v_totals', detail: '', exact: true }] });
  await openProject(page);
  await page.getByRole('tab', { name: 'Documentazione' }).click();
  const index = page.getByRole('complementary', { name: 'Indice documentazione' });
  await expect(index.getByLabel('Copertura')).toContainText('Tabelle documentate50%');
  await index.getByRole('checkbox', { name: 'Solo senza commento' }).check();
  await expect(index.getByRole('button')).toHaveCount(2); // both have an undocumented column
  await index.getByLabel('Cerca nella documentazione').fill('customer_id');
  await expect(index.getByRole('button')).toHaveCount(1);
  await index.getByRole('button', { name: /orders/ }).click();
  const doc = page.getByRole('article', { name: 'Documentazione store.orders' });
  await expect(doc).toContainText('Relazioni');
  await doc.getByLabel('Descrizione customer_id').fill('Cliente che ha ordinato');
  await doc.getByLabel('Descrizione customer_id').press('Enter');
  await expect.poll(async () => (await ops(page)).map((o) => o.op)).toContain('SetComment');
  const c = (await calls(page)).flatMap((x) => x.args.ops ?? []).find((o) => o.op === 'SetComment') as unknown as { column: string; comment: string };
  expect([c.column, c.comment]).toEqual(['customer_id', 'Cliente che ha ordinato']);
  await doc.getByRole('button', { name: 'public.customer' }).first().click();
  await expect(page.getByRole('article', { name: 'Documentazione public.customer' })).toContainText('usata dalla vista store.v_totals');
  await page.getByRole('button', { name: 'Mostra nel diagramma' }).click();
  await expect(page.getByRole('tab', { name: 'Diagramma' })).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('.tnode.sel')).toContainText('customer');
});

test('the inspector documentation links to related tables', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'orders', exact: true }).click();
  await page.locator('.inspector').getByRole('button', { name: 'Altre azioni' }).click();
  await page.getByRole('menuitem', { name: 'Documentazione' }).click();
  const chips = page.getByLabel('Collegata a');
  await chips.getByRole('button', { name: 'public.customer' }).click();
  await expect(page.getByLabel('Nome tabella')).toHaveValue('customer');
});



test('review: editing a note after deleting another edits the right text', async ({ page }) => {
  const d = { diagram: 'Tutte le tabelle', show: 'columns', entities: [{ ref: 'public.customer', x: 0, y: 0 }, { ref: 'store.orders', x: 400, y: 0 }], areas: [], notes: [{ text: 'AAA', x: 0, y: 300 }, { text: 'BBB', x: 300, y: 500 }] };
  await boot(page, { view: { ...VIEW, diagrams: { 'diagrams/main.yaml': d } } });
  await openProject(page);
  await page.locator('.note', { hasText: 'AAA' }).hover();
  await page.locator('.note', { hasText: 'AAA' }).getByRole('button', { name: 'Elimina nota' }).click();
  await expect(page.locator('.note')).toHaveCount(1);
  await page.locator('.note').dblclick();
  await expect(page.getByLabel('Testo della nota')).toHaveValue('BBB');
  await page.getByLabel('Testo della nota').press('Escape');
  expect((await ops(page)).filter((o) => o.op === 'UpdateNote')).toEqual([]);
});

test('review: picked tables belong to their diagram', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.locator('.tnode').nth(0).click({ modifiers: ['Shift'] });
  await expect(page.getByRole('button', { name: /Crea area/ })).toBeVisible();
  await newDiagramMenu(page);
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('X');
  await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  await expect(page.getByRole('button', { name: /Crea area/ })).toHaveCount(0);
});

test('review: a cancelled rename puts the old name back; moving schema asks too', async ({ page }) => {
  await boot(page, { usages: [{ kind: 'view', object: 'store.v_totals', detail: '', exact: true }] });
  await openProject(page);
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  await page.getByLabel('Nome tabella').fill('zzz');
  await page.getByLabel('Nome tabella').press('Enter');
  await page.getByRole('dialog').getByRole('button', { name: 'Annulla' }).click();
  await expect(page.getByLabel('Nome tabella')).toHaveValue('customer');
  await choose(page, page.getByRole('combobox', { name: 'Schema' }), 'store');
  await expect(page.getByRole('dialog')).toContainText('Rinominare public.customer in store.customer?');
  await page.getByRole('dialog').getByRole('button', { name: 'Annulla' }).click();
  expect((await ops(page)).filter((o) => o.op === 'RenameTable')).toEqual([]);
});

test('review: canvas shortcuts do nothing in the documentation view', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('tab', { name: 'Documentazione' }).click();
  await page.locator('body').press('n');
  await page.waitForTimeout(200);
  expect((await ops(page)).filter((o) => o.op === 'CreateTable')).toEqual([]);
});

test('review: an export far zoomed out still has every column name', async ({ page }) => {
  await boot(page);
  await openProject(page);
  for (let i = 0; i < 8; i++) await page.getByRole('button', { name: 'Riduci zoom' }).click();
  await expect(page.locator('.tnode .trow span').first()).toHaveCount(0); // rows are empty this far out
  await viaExport(page, 'Immagine SVG');
  await expect(page.getByRole('status')).toContainText('/tmp/export.svg');
  const svg = ((await calls(page)).find((c) => c.cmd === 'export_diagram')!.args as unknown as { svg: string }).svg;
  expect(svg).toContain('email');
  expect(svg).toContain('customer_id');
});



// ---- Milestone 4: agent activity, coding agents, terminal ----

const reviewItems = [
  { target: { kind: 'Column', table: customer.name, name: 'coupon' }, change: 'Added', mark: { from: 'mcp:claude-code', at: '2026-11-14T10:05:00Z' }, before: null, after: 'coupon text' },
  { target: { kind: 'Table', table: { schema: 'store', name: 'legacy' } }, change: 'Removed', mark: null, before: 'CREATE TABLE store.legacy (\n  id bigint\n);\n', after: null },
];

const twoOnCustomer = [...reviewItems, { target: { kind: 'Column', table: customer.name, name: 'email' }, change: 'Modified', mark: { from: 'mcp:claude-code', at: '2026-11-14T10:04:00Z' }, before: 'email text', after: 'email citext' }];

test('review: grouped by table in the agent panel, marked on the diagram; read, accept one, restore, accept all', async ({ page }) => {
  await boot(page, { view: { ...VIEW, review: twoOnCustomer } });
  await openProject(page);
  const list = page.getByRole('region', { name: 'Modifiche da rivedere' });
  await expect(list).toContainText('3 modifiche da rivedere');
  await expect(page.getByRole('button', { name: 'Agente: 3 da rivedere' })).toBeVisible();
  const node = page.locator('.react-flow__node[data-id="public.customer"]');
  await expect(node.locator('.tmark')).toHaveText('2 modifiche');
  await expect(node.locator('.trow.touched')).toContainText('email');
  // Filter by origin: only deletions (no origin), then all again.
  await list.getByRole('tab', { name: '—' }).click();
  await expect(list.getByText('public.customer')).toHaveCount(0);
  await list.getByRole('tab', { name: 'Tutte' }).click();
  // One change of a table on its own.
  await list.getByRole('button', { name: 'Differenze di public.customer' }).click();
  await expect(list).toContainText('AI · claude-code');
  await list.getByRole('button', { name: 'Accetta colonna email' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Accept', targets: [twoOnCustomer[2].target] });
  await expect(node.locator('.tmark')).toHaveText('1 modifica');
  await list.getByRole('button', { name: 'Differenze di store.legacy' }).click();
  await expect(list.getByRole('group', { name: 'Differenze' })).toContainText('CREATE TABLE store.legacy');
  await list.getByRole('button', { name: 'Ripristina' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Reject', targets: [reviewItems[1].target] });
  await expect(list.getByText('store.legacy')).toHaveCount(0);
  await list.getByRole('button', { name: 'Accetta tutte' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Accept', targets: [reviewItems[0].target] });
  // Nothing left and nothing running: the panel goes, and so do the marks.
  await expect(page.getByRole('region', { name: 'Agente' })).toHaveCount(0);
  await expect(page.locator('.tmark')).toHaveCount(0);
  await expect(page.getByRole('group', { name: 'Revisione sul diagramma' })).toHaveCount(0);
});

test('review on the diagram: the bar goes through the tables, answers, and works with the panel hidden', async ({ page }) => {
  await boot(page, { view: { ...VIEW, review: [...twoOnCustomer, { target: { kind: 'Table', table: orders.name }, change: 'Added', mark: { from: 'mcp:claude-code', at: '2026-11-14T10:00:00Z' }, before: null, after: 'CREATE TABLE store.orders ();' }] } });
  await openProject(page);
  const bar = page.getByRole('group', { name: 'Revisione sul diagramma' });
  await expect(page.locator('.react-flow__node[data-id="store.orders"] .tmark')).toHaveText('Nuova');
  await page.getByRole('button', { name: 'Nascondi agente' }).click();
  await expect(page.getByRole('region', { name: 'Agente' })).toBeHidden();
  await expect(bar).toContainText('public.customer1 di 3');
  await bar.getByRole('button', { name: 'Modifica successiva' }).click();
  await expect(page.locator('.react-flow__node[data-id="public.customer"] .tnode')).toHaveClass(/ at/);
  await bar.getByRole('button', { name: 'Modifica successiva' }).click();
  await expect(bar).toContainText('store.orders2 di 3');
  await bar.getByRole('button', { name: 'Modifica precedente' }).click();
  await bar.getByRole('button', { name: 'Accetta' }).click(); // the whole table at once
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Accept', targets: [twoOnCustomer[0].target, twoOnCustomer[2].target] });
  await expect(bar).toContainText('store.orders1 di 2'); // on to the next one
  await expect(page.locator('.react-flow__node[data-id="store.orders"] .tnode')).toHaveClass(/ at/);
  // The button brings the panel back, on the same change.
  await page.getByRole('button', { name: /^Agente: 2 da rivedere/ }).click();
  await expect(page.getByRole('button', { name: 'Differenze di store.orders' })).toHaveAttribute('aria-expanded', 'true');
});

test('with the agent on the right the table is a card on the diagram; without it, the right panel', async ({ page }) => {
  await boot(page, { agents });
  await openProject(page);
  const width = () => page.locator('.canvas').evaluate((e) => Math.round(e.getBoundingClientRect().width));
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  await expect(page.locator('.inspector:not(.float)')).toBeVisible();
  await page.getByRole('button', { name: 'Agente', exact: true }).click();
  await page.getByRole('menuitem', { name: /Claude Code/ }).click();
  await expect(page.locator('.inspector.float')).toBeVisible();
  const withCard = await width();
  await page.getByRole('button', { name: 'Chiudi pannello' }).click();
  expect(await width()).toBe(withCard); // the card takes no room from the diagram
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  await page.getByRole('button', { name: 'Nascondi agente' }).click();
  await expect(page.locator('.inspector:not(.float)')).toBeVisible();
});

test('tables an agent is reading are outlined for a while', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const read = (tables: Record<string, number>) => page.evaluate((payload) =>
    (window as unknown as { __TAURI_INTERNALS__: { invoke: (cmd: string, args: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__.invoke('plugin:event|emit', { event: 'project://reading', payload }), tables);
  const node = (k: string) => page.locator(`.react-flow__node[data-id="${k}"]`);
  await read({ 'store.orders': 1500, 'public.customer': 60_000, 'public.gone': 60_000 });
  await expect(node('store.orders').getByText('In lettura')).toBeVisible();
  await expect(node('public.customer').locator('.tnode')).toHaveCSS('border-top-style', 'dashed');
  await expect(page.locator('.topbar .agent-btn')).toHaveText('Agente'); // it runs in another terminal: the button still starts one here
  await expect(node('store.orders').getByText('In lettura')).toHaveCount(0);
  await expect(node('public.customer').getByText('In lettura')).toBeVisible();
});

test('the version is in the status bar; asked by hand, the check says there is nothing new or why it failed', async ({ page }) => {
  await boot(page);
  const badge = page.locator('.statusbar .ver');
  await expect(badge).toHaveText('v0.1.5'); // before any Project is open
  await expect(page.locator('.upd-toast')).toHaveCount(0);
  await openProject(page);
  await badge.click();
  await expect(page.getByRole('dialog')).toContainText("Hai l'ultima versione: 0.1.5.");
  await page.keyboard.press('Escape');
  await page.evaluate(() => { (window as unknown as { __OPEN_SCHEMA_E2E__: { updateError: string } }).__OPEN_SCHEMA_E2E__.updateError = 'Impossibile controllare: rete assente'; });
  await viaMore(page, 'Controlla aggiornamenti');
  await expect(page.getByRole('alert')).toHaveText('Impossibile controllare: rete assente');
  await expect(page.getByRole('dialog')).toContainText('releases/latest');
});

test('a new version is announced at start, can wait, and installs with its progress', async ({ page }) => {
  await boot(page, { update: { version: '0.2.0', notes: { en: '- Test news', it: 'Prima riga.\n\n- Novità di prova con `codice`\n- **Seconda**' } }, installError: 'Aggiornamento non installato: firma non valida' });
  const toast = page.locator('.upd-toast');
  await expect(toast).toContainText('È disponibile la versione 0.2.0');
  await toast.getByRole('button', { name: 'Più tardi' }).click();
  await expect(toast).toHaveCount(0);
  await openProject(page);
  await page.getByRole('button', { name: 'Aggiorna alla 0.2.0' }).click();
  const dialog = page.getByRole('dialog');
  const notes = dialog.getByRole('region', { name: 'Novità' });
  await expect(notes.getByRole('listitem')).toHaveText(['Novità di prova con codice', 'Seconda']);
  await expect(notes.locator('code')).toHaveText('codice');
  await dialog.getByRole('button', { name: 'Aggiorna e riavvia' }).click();
  await expect(dialog).toContainText('Scaricamento: 5,0 di 10,0 MB');
  await page.keyboard.press('Escape'); // it goes on: not closed by mistake
  await expect(dialog).toBeVisible();
  await expect(dialog.getByRole('alert')).toContainText('firma non valida');
  await dialog.getByRole('button', { name: 'Chiudi' }).last().click();
  await expect(dialog).toHaveCount(0);
});

test('an update that cannot be looked for at start says nothing', async ({ page }) => {
  await boot(page, { updateError: 'rete assente' });
  await openProject(page);
  await expect(page.locator('.statusbar .ver')).toHaveText('v0.1.5');
  await expect(page.getByRole('alert')).toHaveCount(0);
});

test('no agent panel without an agent or changes to review', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await expect(page.getByRole('region', { name: 'Agente' })).toHaveCount(0);
  await expect(page.getByRole('group', { name: 'Revisione sul diagramma' })).toHaveCount(0);
});

const agents = {
  agents: [
    { id: 'claude', name: 'Claude Code', bin: 'claude', launch: 'claude', file: '.mcp.json', steps: 'Approva il server.', prompt_arg: '', found: true, linked: false },
    { id: 'codex', name: 'Codex', bin: 'codex', launch: 'codex', file: '.codex/config.toml', steps: 'Rendi fidata la cartella.', prompt_arg: '', found: false, linked: true },
    { id: 'gemini', name: 'Gemini CLI', bin: 'gemini', launch: 'gemini', file: '.gemini/settings.json', steps: 'x', prompt_arg: '-i', found: false, linked: false },
  ],
  command: null,
};
const preview = [
  { path: '.mcp.json', before: null, after: '{ "mcpServers": {} }', error: null },
  { path: '.codex/config.toml', before: 'bad', after: 'bad', error: 'TOML non valido: non modificato' },
  { path: 'AGENTS.md', before: null, after: '<!-- open-schema:begin v0.1.0 -->', error: null },
];

test('collega coding agent: preselection, preview, write, approval steps', async ({ page }) => {
  await boot(page, { agents, preview });
  await openProject(page);
  await viaMore(page, 'Collega coding agent');
  const dlg = page.getByRole('dialog');
  await expect(dlg.getByRole('checkbox', { name: /Claude Code/ })).toBeChecked();
  await expect(dlg.getByRole('checkbox', { name: /Codex/ })).toBeChecked();
  await expect(dlg.getByRole('checkbox', { name: /Gemini/ })).not.toBeChecked();
  await expect(dlg.getByText('collegato')).toBeVisible();
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
  await dlg.getByRole('button', { name: 'Copia la frase' }).click();
  await expect(dlg.getByRole('button', { name: 'Copiata' })).toBeVisible();
  expect(await page.evaluate(() => navigator.clipboard.readText())).toContain('open-schema agent-setup');
  await dlg.getByRole('button', { name: 'Installa il comando' }).click();
  await expect.poll(async () => (await calls(page)).some((c) => c.cmd === 'command_install')).toBe(true);
  await dlg.getByRole('button', { name: 'Anteprima' }).click();
  await expect(dlg.getByText('non modificato', { exact: true })).toBeVisible();
  await expect(dlg.getByText('TOML non valido')).toBeVisible();
  await dlg.getByRole('button', { name: 'Scrivi i file' }).click();
  await expect(dlg.getByText('Approva il server.')).toBeVisible();
  // The connected agent (found on the PATH) starts in the terminal, docked right.
  const term = page.getByRole('region', { name: 'Agente' });
  await expect(term.locator('.term-view')).toHaveCount(1);
  await expect(chip(page)).toHaveText('Claude Code');
  await expect(page.locator('.workspace.dock-right')).toBeVisible();
  await expect.poll(async () => (await calls(page)).filter((c) => c.cmd === 'term_open').map((c) => (c.args as unknown as { launch: string | null }).launch)).toContain('claude');
  await expect(dlg.getByText('.mcp.json, AGENTS.md')).toBeVisible();
  const apply = (await calls(page)).find((c) => c.cmd === 'agents_apply')!.args as unknown as { ids: string[]; unlink: boolean; preview: unknown[] };
  expect(apply).toEqual({ ids: ['claude', 'codex'], unlink: false, preview });
  await dlg.getByRole('button', { name: 'Fatto' }).click();
  await expect(dlg).toHaveCount(0);
});

test('with a dialog open the diagram shortcuts do nothing; Escape closes it and they work again', async ({ page }) => {
  await boot(page, { agents, preview: [] });
  await openProject(page);
  await page.getByRole('button', { name: 'customer' }).click(); // Delete would offer to delete it
  await viaMore(page, 'Collega coding agent');
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('button', { name: 'Chiudi' }).first().focus();
  for (const key of ['n', 'Delete', 'Control+z', 'Control+y', 'Control+k']) await page.keyboard.press(key);
  await expect(dialog).toHaveCount(1);
  expect((await calls(page)).map((c) => c.cmd).filter((c) => c.startsWith('model_'))).toEqual([]);
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(page.getByLabel('Nome tabella')).toHaveValue('customer'); // the selection is kept
  await page.keyboard.press('n');
  await expect(page.locator('.tnode')).toHaveCount(3);
});

test('scollega previews the removal first', async ({ page }) => {
  await boot(page, { agents, preview: [{ path: '.codex/config.toml', before: 'x', after: null, error: null }] });
  await openProject(page);
  await viaMore(page, 'Collega coding agent');
  await page.getByRole('button', { name: 'Scollega…' }).click();
  await expect(page.getByText('eliminato')).toBeVisible();
  await page.getByRole('dialog').getByRole('button', { name: 'Scollega', exact: true }).click();
  await expect.poll(async () => ((await calls(page)).find((c) => c.cmd === 'agents_apply')?.args as unknown as { unlink: boolean })?.unlink).toBe(true);
});

/** What is on screen in the agent panel, and its menu. */
const chip = (page: Page) => page.getByRole('button', { name: 'Agenti e terminali' });
async function viaChip(page: Page, item: string | RegExp) { await chip(page).click(); await page.getByRole('menu', { name: 'Agenti e terminali' }).getByRole('menuitem', { name: item }).click(); }

/** The top bar button asks what to start; "Solo terminale" is a plain shell. */
async function openShell(page: Page) {
  await page.getByRole('button', { name: 'Agente', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Solo terminale' }).click();
}

test('agent button: asks which agent, starts it on the right, then shows and hides it', async ({ page }) => {
  await boot(page, { agents });
  await openProject(page);
  const button = page.locator('.topbar .agent-btn');
  const panel = page.getByRole('region', { name: 'Agente' });
  const launched = async () => (await calls(page)).filter((c) => c.cmd === 'term_open').map((c) => (c.args as unknown as { launch: string | null }).launch);
  await button.click();
  const menu = page.getByRole('menu', { name: 'Quale agente?' });
  await expect(menu.getByRole('menuitem', { name: /Codex/ })).toHaveCount(0); // not on the PATH
  await expect(panel).toHaveCount(0); // nothing starts before the choice
  await menu.getByRole('menuitem', { name: /Claude Code/ }).click();
  await expect(chip(page)).toHaveText('Claude Code');
  await expect(page.locator('.workspace.dock-right')).toBeVisible();
  await expect(panel.locator('.term-view:not([hidden]) .xterm-helper-textarea')).toBeFocused();
  expect(new Set(await launched())).toEqual(new Set(['claude']));
  // Running: the button hides and shows the same agent, without asking or starting another.
  const starts = (await launched()).length;
  await expect(button).toHaveAttribute('aria-pressed', 'true');
  await button.click();
  await expect(panel).toBeHidden();
  await button.click();
  await expect(chip(page)).toHaveText('Claude Code');
  expect((await launched()).length).toBe(starts);
  // Closed: the button asks again, and a plain shell does not bring the old agent back.
  await viaChip(page, 'Chiudi Claude Code');
  await expect(panel).toHaveCount(0);
  await openShell(page);
  await expect(chip(page)).toHaveText('Shell');
});

test('menus and drop-downs close on a click anywhere else', async ({ page }) => {
  await boot(page, { agents });
  await openProject(page);
  await openShell(page);
  await page.locator('.sidebar .tree-row', { hasText: 'orders' }).first().click();
  const popup = page.locator('[role=menu], .select-list');
  const center = async (sel: string, dx = 0.5, dy = 0.5) => { const b = (await page.locator(sel).first().boundingBox())!; return [b.x + b.width * dx, b.y + b.height * dy] as const; };
  const places = {
    canvas: await center('.canvas', 0.5, 0.03), 'top bar': await center('.topbar > .spacer'), 'panel edge': await center('.workspace > .resizer.term', 0.3),
    terminal: await center('.xterm-screen', 0.6, 0.8), inspector: await center('.inspector', 0.01, 0.6),
  };
  const triggers = page.locator('[aria-haspopup]:visible:not(:disabled)');
  const n = await triggers.count();
  expect(n).toBeGreaterThan(6);
  const stuck: string[] = [];
  for (let i = 0; i < n; i++) {
    const name = await triggers.nth(i).evaluate((e) => e.getAttribute('aria-label') ?? e.textContent);
    for (const [place, [x, y]] of Object.entries(places)) {
      await triggers.nth(i).click();
      await expect(popup, `${name} opens`).toHaveCount(1);
      await page.mouse.click(x, y);
      if (await popup.count()) { stuck.push(`${name} / ${place}`); await page.keyboard.press('Escape'); if (await popup.count()) await triggers.nth(i).click(); }
      if (!(await page.locator('.inspector').count())) await page.locator('.sidebar .tree-row', { hasText: 'orders' }).first().click();
    }
  }
  expect(stuck).toEqual([]);
});

test('terminal: closed by default, several at once, agents, dock, hide keeps the shells', async ({ page }) => {
  await boot(page, { agents });
  await openProject(page);
  const panel = page.getByRole('region', { name: 'Agente' });
  await expect(panel).toHaveCount(0);
  await openShell(page);
  await expect(panel).toBeVisible();
  await expect(panel.locator('.xterm')).toBeVisible();
  await expect(panel.locator('.xterm-rows, canvas').first()).toBeAttached();
  // The keyboard goes to the shell, not to the button just pressed: a Space there would close the panel.
  const typed = async () => (await calls(page)).filter((c) => c.cmd === 'term_write').map((c) => (c.args as unknown as { data: string }).data).join('');
  await expect(panel.locator('.xterm-helper-textarea')).toBeFocused();
  await page.keyboard.type('ls -la');
  await page.keyboard.press('Enter');
  await expect.poll(typed).toBe('ls -la\r');
  // A click on the edge of the panel, on the tab bar or on the tab gives it back the keyboard.
  const box = (await panel.boundingBox())!;
  for (const [x, y] of [[box.x + 4, box.y + 80], [box.x + box.width / 2, box.y + 20], [box.x + 25, box.y + 20], [box.x + 80, box.y + 80]]) {
    await page.getByPlaceholder('Cerca oggetti…').click();
    await expect(panel.locator('.xterm-helper-textarea')).not.toBeFocused();
    await page.mouse.click(x, y);
    await expect(panel.locator('.xterm-helper-textarea')).toBeFocused();
  }
  await expect(panel).toBeVisible();
  await viaChip(page, 'Nuovo terminale');
  await expect(panel.getByRole('tab')).toHaveCount(2);
  await expect(panel.locator('.term-view:not([hidden]) .xterm-helper-textarea')).toBeFocused();
  await chip(page).click();
  await expect(page.getByRole('menuitem', { name: 'Codex' })).toHaveCount(0); // not on the PATH
  await page.getByRole('menuitem', { name: 'Claude Code' }).click();
  await expect(panel.getByRole('tab', { name: /Claude Code/ })).toHaveAttribute('aria-selected', 'true');
  // Shells alive = opened − closed (the dev server's StrictMode mounts each tab twice).
  const live = async () => { const c = await calls(page); return c.filter((x) => x.cmd === 'term_open').length - c.filter((x) => x.cmd === 'term_close').length; };
  await expect.poll(live).toBe(3);
  expect((await calls(page)).filter((c) => c.cmd === 'term_open').map((c) => (c.args as unknown as { launch: string | null }).launch)).toContain('claude');
  await page.getByRole('button', { name: 'Sposta a destra' }).click();
  await expect(page.locator('.workspace.dock-right')).toBeVisible();
  await panel.getByRole('button', { name: 'Chiudi Claude Code' }).click();
  await expect.poll(live).toBe(2);
  await panel.getByRole('button', { name: 'Nascondi agente' }).click();
  await expect(panel).toBeHidden();
  await page.locator('.topbar .agent-btn').click();
  await expect(panel.getByRole('tab')).toHaveCount(2);
  await expect(panel.locator('.term-view:not([hidden]) .xterm-helper-textarea')).toBeFocused();
  expect(await live()).toBe(2);
});

test('rifiuta tutte rejects what the origin filter shows', async ({ page }) => {
  await boot(page, { view: { ...VIEW, review: reviewItems } });
  await openProject(page);
  const feed = page.getByRole('region', { name: 'Modifiche da rivedere' });
  await feed.getByRole('tab', { name: 'AI · claude-code' }).click();
  await feed.getByRole('button', { name: 'Rifiuta tutte' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Reject', targets: [reviewItems[0].target] });
  // Its origin is gone: the filter falls back to everything.
  await expect(feed.getByText('store.legacy')).toBeVisible();
});

test('panels resize with the mouse and keep their size', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const width = (sel: string) => page.locator(sel).first().evaluate((e) => e.getBoundingClientRect().width);
  const drag = async (name: string, dx: number, dy = 0) => {
    const box = (await page.getByRole('separator', { name }).boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width / 2 + dx, box.y + box.height / 2 + dy, { steps: 4 });
    await page.mouse.up();
  };
  const side0 = await width('.sidebar');
  await drag('Larghezza della barra laterale', 100);
  expect(await width('.sidebar')).toBe(side0 + 100);
  // A narrow canvas wraps its toolbar instead of covering the sidebar.
  await drag('Larghezza della barra laterale', 2000);
  const tools = await page.locator('.canvas-tools').boundingBox();
  const bar = await page.locator('.sidebar').first().boundingBox();
  expect(tools!.x).toBeGreaterThanOrEqual(bar!.x + bar!.width);
  await drag('Larghezza della barra laterale', -1000);
  expect(await width('.sidebar')).toBe(170);
  await page.locator('.sidebar').getByRole('button', { name: 'customer', exact: true }).click();
  const insp0 = await width('.inspector');
  await drag('Larghezza del pannello proprietà', -50);
  expect(await width('.inspector')).toBe(insp0 + 50);
  await openShell(page);
  const h = () => page.locator('.term-panel').evaluate((e) => e.getBoundingClientRect().height);
  const h0 = await h();
  await drag("Altezza del terminale", 0, -80);
  expect(await h()).toBe(h0 + 80);
  // On the right: the column of the agent.
  await page.getByRole('button', { name: 'Sposta a destra' }).click();
  const panel0 = await width('.term-panel');
  await drag('Larghezza della colonna destra', -60);
  expect(await width('.term-panel')).toBe(panel0 + 60);
  await page.getByRole('separator', { name: 'Larghezza della colonna destra' }).focus();
  await page.keyboard.press('ArrowLeft');
  expect(await width('.term-panel')).toBe(panel0 + 76);
  await page.reload();
  await openProject(page);
  expect(await width('.sidebar')).toBe(170);
  await openShell(page);
  expect(await width('.term-panel')).toBe(panel0 + 76);
});

test('an agent already connected can still be started from Collega', async ({ page }) => {
  await boot(page, { agents, preview: [] });
  await openProject(page);
  await viaMore(page, 'Collega coding agent');
  await page.getByRole('button', { name: 'Anteprima' }).click();
  await expect(page.getByText('Niente da cambiare.')).toBeVisible();
  await page.getByRole('button', { name: 'Avvia' }).click();
  await expect(chip(page)).toHaveText('Claude Code');
});

// ---- Milestone 4.5: Cardinality, right-click menus, Select, Analizza ----

type AnyOp = { op: string; table?: { name: string }; column?: { name: string; data_type: string }; foreign_key?: { name: string; columns: string[]; ref_table: { name: string }; ref_columns: string[] }; constraint?: { name: string; kind: unknown }; name?: string };
const allOps = async (page: Page) => (await ops(page)) as unknown as AnyOp[];

async function dragTo(page: Page, from: { table: string; handle: string }, to: { table: string; handle?: string }) {
  const node = (t: string) => page.locator(`.react-flow__node[data-id="${t}"]`);
  const src = node(from.table).locator(`[data-handleid="${from.handle}"]`);
  await src.locator('..').hover();
  const a = (await src.boundingBox())!;
  const target = to.handle ? node(to.table).locator(`[data-handleid="${to.handle}"]`) : node(to.table).locator('.tnode-h');
  const b = (await target.boundingBox())!;
  await page.mouse.move(a.x + a.width / 2, a.y + a.height / 2);
  await page.mouse.down();
  await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2, { steps: 8 });
  await page.mouse.up();
  return page.getByRole('menu', { name: 'Tipo di relazione' });
}

test('the drop asks the Cardinality: 1:1 adds a UNIQUE, 1:N puts the FK on the target, a header drop makes the column', async ({ page }) => {
  await boot(page);
  await openProject(page);
  // Escape: nothing happens.
  let menu = await dragTo(page, { table: 'public.customer', handle: 'email-rs' }, { table: 'store.orders', handle: 'id-l' });
  await expect(menu.getByRole('menuitem')).toHaveText([/^N:1/, /^1:1/, /^1:N/]);
  await expect(menu.getByRole('menuitem').first()).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(menu).toHaveCount(0);
  expect(await allOps(page)).toEqual([]);
  // 1:1: the FK on the dragged table plus a UNIQUE, one undoable batch.
  menu = await dragTo(page, { table: 'public.customer', handle: 'email-rs' }, { table: 'store.orders', handle: 'id-l' });
  await menu.getByRole('menuitem', { name: /^1:1/ }).click();
  await expect.poll(async () => (await calls(page)).filter((c) => c.cmd === 'model_apply').length).toBe(1);
  expect((await allOps(page)).map((o) => [o.op, o.table?.name, o.foreign_key?.columns ?? o.constraint?.name])).toEqual([
    ['AddForeignKey', 'customer', ['email']], ['AddConstraint', 'customer', 'customer_email_key'],
  ]);
  // 1:N onto the header of orders: a new column named after customer's key (customer_id is taken).
  menu = await dragTo(page, { table: 'public.customer', handle: 'id-rs' }, { table: 'store.orders' });
  await menu.getByRole('menuitem', { name: /^1:N/ }).click();
  await expect.poll(async () => (await allOps(page)).length).toBe(4);
  const [col, fk] = (await allOps(page)).slice(2);
  expect([col.op, col.table?.name, col.column?.name, col.column?.data_type]).toEqual(['AddColumn', 'orders', 'customer_id_2', 'bigint']);
  expect([fk.op, fk.table?.name, fk.foreign_key?.columns, fk.foreign_key?.ref_table.name, fk.foreign_key?.ref_columns]).toEqual(['AddForeignKey', 'orders', ['customer_id_2'], 'customer', ['id']]);
  await expect(page.locator('.tnode', { hasText: 'orders' })).toContainText('customer_id_2');
  // A table linked to itself: no 1:N.
  menu = await dragTo(page, { table: 'public.customer', handle: 'email-rs' }, { table: 'public.customer', handle: 'id-l' });
  await expect(menu.getByRole('menuitem')).toHaveText([/^N:1/, /^1:1/]);
  await page.keyboard.press('Escape');
});

test('arcs show Cardinality and optionality; right click and the Inspector switch 1:1 / N:1', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const edge = page.locator('.react-flow__edge').first();
  const path = edge.locator('path.react-flow__edge-path');
  // orders.customer_id accepts NULL: zero-or-one at the customer end, many at the orders end.
  await expect(path).toHaveAttribute('marker-start', 'url(#crow-zero-one)');
  await expect(path).toHaveAttribute('marker-end', 'url(#crow-many)');
  // A point on the arc, in page coordinates.
  const mid = () => path.evaluate((p: SVGPathElement) => { const q = p.getPointAtLength(p.getTotalLength() / 2), m = p.getScreenCTM()!; return { x: q.x * m.a + m.e, y: q.y * m.d + m.f }; });
  const rightClickArc = async () => { const m = await mid(); await page.mouse.click(m.x, m.y, { button: 'right' }); };
  const m0 = await mid();
  await page.mouse.move(m0.x, m0.y);
  await expect(page.locator('.edge-tip')).toContainText('store.orders → public.customer');
  await expect(page.locator('.edge-tip')).toContainText('N:1');
  await expect(page.locator('.edge-tip')).toContainText('opzionale');
  // Right click on the arc: 1:1 adds the UNIQUE; the arc changes.
  await rightClickArc();
  const menu = page.getByRole('menu', { name: 'Chiave esterna orders_customer_id_fkey' });
  await expect(menu.getByRole('menuitemradio', { name: /N:1/ })).toHaveAttribute('aria-checked', 'true');
  await menu.getByRole('menuitemradio', { name: /1:1/ }).click();
  await expect(path).toHaveAttribute('marker-end', 'url(#crow-one)');
  expect((await allOps(page)).at(-1)).toMatchObject({ op: 'AddConstraint', constraint: { name: 'orders_customer_id_key', kind: { Unique: { columns: ['customer_id'] } } } });
  // The Inspector shows it and switches back to N:1 (the UNIQUE goes).
  await page.locator('.tnode', { hasText: 'orders' }).click();
  await page.getByRole('button', { name: 'Relazione orders_customer_id_fkey' }).click();
  const seg = page.getByRole('radiogroup', { name: 'Cardinalità di orders_customer_id_fkey' });
  await expect(seg.getByRole('radio', { name: '1:1' })).toHaveAttribute('aria-checked', 'true');
  await seg.getByRole('radio', { name: 'N:1' }).click();
  await expect(path).toHaveAttribute('marker-end', 'url(#crow-many-on)'); // highlighted: its table is selected
  expect((await allOps(page)).at(-1)).toMatchObject({ op: 'DropConstraint', name: 'orders_customer_id_key' });
  // Delete from the arc menu.
  await rightClickArc();
  await page.getByRole('menuitem', { name: 'Elimina chiave esterna' }).click();
  await expect(page.locator('.react-flow__edge')).toHaveCount(0);
});

test('right click on the canvas, a table and a note opens their menus', async ({ page }) => {
  await boot(page);
  await openProject(page);
  // Canvas: new table at the point, new note, area needs picked tables.
  await page.locator('.react-flow__pane').click({ button: 'right', position: { x: 300, y: 500 } });
  const canvasMenu = page.getByRole('menu', { name: 'Diagramma' });
  await expect(canvasMenu.getByRole('menuitem', { name: 'Nuova area' })).toBeDisabled();
  await expect(canvasMenu.getByRole('menuitem', { name: /Analizza/ })).toHaveCount(0); // no agent linked
  await canvasMenu.getByRole('menuitem', { name: 'Nuova nota' }).click();
  await expect(page.locator('.note')).toHaveCount(1);
  // The note: edit its text, then delete it.
  await page.locator('.note').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Modifica testo…' }).click();
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('Rivedere');
  await page.getByRole('dialog').getByRole('button', { name: 'OK' }).click();
  await expect(page.locator('.note')).toContainText('Rivedere');
  await page.locator('.note').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Elimina nota' }).click();
  await expect(page.locator('.note')).toHaveCount(0);
  // A table: show only keys, open it, delete asks first.
  await page.locator('.react-flow__node[data-id="public.customer"] .tnode').click({ button: 'right' });
  const tableMenu = page.getByRole('menu', { name: 'Tabella public.customer' });
  await expect(tableMenu.getByRole('menuitemradio', { name: 'Tutte le colonne' })).toHaveAttribute('aria-checked', 'true');
  await expect(tableMenu.getByRole('menuitem', { name: 'Togli dal diagramma' })).toHaveCount(0); // "Tutte le tabelle"
  await tableMenu.getByRole('menuitemradio', { name: 'Solo chiavi' }).click();
  await expect(page.locator('.react-flow__node[data-id="public.customer"] .tnode').locator('.trow')).toHaveCount(1);
  expect((await allOps(page)).at(-1)).toMatchObject({ op: 'SetEntityColumns', table: 'public.customer', columns: ['id'] });
  await page.locator('.react-flow__node[data-id="public.customer"] .tnode').click({ button: 'right' });
  await tableMenu.getByRole('menuitemradio', { name: 'Tutte le colonne' }).click();
  expect((await allOps(page)).at(-1)).toMatchObject({ op: 'SetEntityColumns', columns: null });
  await page.locator('.react-flow__node[data-id="public.customer"] .tnode').click({ button: 'right' });
  await tableMenu.getByRole('menuitem', { name: "Apri nell'Inspector" }).click();
  await expect(page.getByLabel('Nome tabella')).toHaveValue('customer');
  await page.locator('.react-flow__node[data-id="public.customer"] .tnode').click({ button: 'right' });
  await tableMenu.getByRole('menuitem', { name: 'Elimina tabella…' }).click();
  await expect(page.getByRole('dialog')).toContainText('Eliminare public.customer?');
  await page.getByRole('dialog').getByRole('button', { name: 'Annulla' }).click();
  // Arrow keys move in the menu; a click elsewhere closes it.
  await page.locator('.react-flow__pane').click({ button: 'right', position: { x: 300, y: 500 } });
  await expect(canvasMenu.getByRole('menuitem').first()).toBeFocused();
  await page.keyboard.press('ArrowUp');
  await expect(canvasMenu.getByRole('menuitem', { name: 'Adatta alla vista' })).toBeFocused();
  await page.keyboard.press('ArrowDown');
  await expect(canvasMenu.getByRole('menuitem', { name: 'Nuova tabella qui' })).toBeFocused();
  await page.mouse.click(700, 120);
  await expect(canvasMenu).toHaveCount(0);
});

test('the theme is dark or light, chosen from "Altre azioni" and remembered', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('popStyle', 'smoke')); // left by an older version: no effect
  await boot(page);
  await openProject(page);
  const root = page.locator('html');
  await page.locator('.topbar').getByRole('button', { name: 'Altre azioni' }).click();
  await expect(page.getByRole('menuitemradio')).toHaveText(['Tema scuro', 'Tema chiaro']);
  await page.getByRole('menuitemradio', { name: 'Tema chiaro' }).click();
  await expect(root).toHaveAttribute('data-theme', 'light');
  await expect(root).not.toHaveAttribute('data-pop');
  // A running terminal follows the switch.
  await openShell(page);
  const paper = () => page.locator('.term-view .xterm-scrollable-element').first().evaluate((e) => getComputedStyle(e).backgroundColor);
  const light = await paper();
  await viaMore(page, 'Tema scuro', 'menuitemradio');
  await expect.poll(paper).not.toBe(light);
  await viaMore(page, 'Tema chiaro', 'menuitemradio');
  await expect.poll(paper).toBe(light);
  await page.reload();
  await openProject(page);
  await expect(root).toHaveAttribute('data-theme', 'light');
});

test('the app drop-down lists work with the keyboard', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.locator('.tnode', { hasText: 'orders' }).click();
  await page.getByRole('button', { name: 'Relazione orders_customer_id_fkey' }).click();
  const list = page.getByRole('combobox', { name: 'ON DELETE di orders_customer_id_fkey' });
  await expect(list).toHaveText('CASCADE');
  await list.focus();
  await page.keyboard.press('ArrowDown');
  const box = page.getByRole('listbox');
  await expect(box.getByRole('option', { name: 'CASCADE' })).toHaveAttribute('aria-selected', 'true');
  await expect(list).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('ArrowDown'); // SET NULL
  await page.keyboard.press('Enter');
  await expect(box).toHaveCount(0);
  await expect(list).toBeFocused();
  expect((await allOps(page)).at(-1)).toMatchObject({ op: 'AddForeignKey', foreign_key: { on_delete: 'SetNull' } } as never);
  // Escape closes without choosing; typing jumps to an option.
  await page.keyboard.press(' ');
  await page.keyboard.press('Escape');
  await expect(box).toHaveCount(0);
  const n = (await allOps(page)).length;
  await page.keyboard.press('Enter');
  await page.keyboard.press('r');
  await expect(box.locator('.menu-item.active')).toHaveText('RESTRICT');
  await page.keyboard.press('Home');
  await expect(box.locator('.menu-item.active')).toHaveText('NO ACTION');
  await page.keyboard.press('Tab');
  await expect(box).toHaveCount(0);
  expect((await allOps(page)).length).toBe(n);
});

test('Analizza: only with a linked agent; opens an agent tab with the analysis of the diagram or of a table', async ({ page }) => {
  const linked = { ...agents, agents: agents.agents.map((a) => (a.id === 'gemini' ? { ...a, found: true, linked: true } : a.id === 'claude' ? { ...a, linked: true } : a)) };
  const diagram = (name: string, refs: string[]) => ({ diagram: name, show: 'columns', entities: refs.map((ref, i) => ({ ref, x: i * 300, y: 0 })), areas: [], notes: [] });
  await boot(page, { agents: linked, view: { ...VIEW, diagrams: { 'diagrams/vendite.yaml': diagram('Vendite', ['store.orders']), 'diagrams/vuoto.yaml': diagram('Vuoto', []) } } });
  await openProject(page);
  // Codex is linked but not installed: not offered.
  await viaMore(page, 'Analizza il Progetto');
  await expect(page.getByRole('menuitemradio', { name: 'Claude Code' })).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByRole('menuitemradio')).toHaveText(['Claude Code', 'Gemini CLI']);
  await page.getByRole('menuitemradio', { name: 'Gemini CLI' }).click();
  await expect(chip(page)).toHaveText('Analisi · Gemini CLI');
  const opened = async () => (await calls(page)).filter((c) => c.cmd === 'term_open').map((c) => c.args as unknown as { launch: string; analyze: string[] | null });
  await expect.poll(async () => (await opened()).at(-1)).toEqual(expect.objectContaining({ launch: 'gemini', analyze: [] }));
  // The last agent used is remembered; one table from its menu.
  await viaMore(page, 'Analizza il Progetto');
  await expect(page.getByRole('menuitemradio', { name: 'Gemini CLI' })).toHaveAttribute('aria-checked', 'true');
  await page.keyboard.press('Escape');
  await page.locator('.react-flow__node[data-id="store.orders"] .tnode').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Analizza questa tabella' }).click();
  await expect.poll(async () => (await opened()).at(-1)?.analyze).toEqual(['store.orders']);
  await page.locator('.react-flow__pane').click({ button: 'right', position: { x: 300, y: 500 } });
  await expect(page.getByRole('menuitem', { name: 'Analizza il Progetto' })).toBeVisible();
  await page.keyboard.press('Escape');
  // On a diagram: only its tables; an empty diagram is refused (empty = whole Project).
  await page.getByRole('navigation', { name: 'Diagrammi' }).getByRole('button', { name: 'Vendite', exact: true }).click();
  await viaMore(page, 'Analizza il diagramma');
  await page.getByRole('menuitemradio', { name: 'Gemini CLI' }).click();
  await expect.poll(async () => (await opened()).at(-1)?.analyze).toEqual(['store.orders']);
  const before = (await opened()).length;
  await page.getByRole('navigation', { name: 'Diagrammi' }).getByRole('button', { name: 'Vuoto', exact: true }).click();
  await page.locator('.react-flow__pane').click({ button: 'right', position: { x: 300, y: 500 } });
  await page.getByRole('menuitem', { name: 'Analizza il diagramma' }).click();
  await expect(page.getByRole('alert')).toContainText('Il diagramma è vuoto');
  expect((await opened()).length).toBe(before);
});

test('Analizza: hidden without linked agents, disabled when the linked one is not installed', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.locator('.topbar').getByRole('button', { name: 'Altre azioni' }).click();
  await expect(page.getByRole('menuitem', { name: 'Collega coding agent' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: /Analizza/ })).toHaveCount(0);
});

test('Analizza: a linked agent that is not installed leaves the command disabled', async ({ page }) => {
  await boot(page, { agents }); // codex is linked but not on the PATH
  await openProject(page);
  await page.locator('.topbar').getByRole('button', { name: 'Altre azioni' }).click();
  await expect(page.getByRole('menuitem', { name: 'Analizza il Progetto' })).toBeDisabled();
  await page.keyboard.press('Escape');
  await page.locator('.react-flow__node[data-id="store.orders"] .tnode').click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Analizza questa tabella' })).toHaveCount(0);
});

test('keys typed in a drop-down list or a menu are not canvas shortcuts; Tab closes a menu', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.locator('.react-flow__node[data-id="store.orders"] .tnode').click();
  await page.getByRole('button', { name: 'Relazione orders_customer_id_fkey' }).click();
  const list = page.getByRole('combobox', { name: 'ON DELETE di orders_customer_id_fkey' });
  await list.focus();
  await page.keyboard.press('n'); // type-ahead in the list, not "new table"
  await page.keyboard.press('Delete');
  await page.keyboard.press('Control+z');
  await expect(page.locator('.tnode')).toHaveCount(2);
  await expect(page.getByRole('dialog')).toHaveCount(0);
  expect((await calls(page)).filter((c) => c.cmd === 'model_undo')).toEqual([]);
  // A context menu: N does nothing either, Tab closes it.
  await page.locator('.react-flow__pane').click({ button: 'right', position: { x: 300, y: 500 } });
  await page.keyboard.press('n');
  await expect(page.locator('.tnode')).toHaveCount(2);
  await page.keyboard.press('Tab');
  await expect(page.getByRole('menu', { name: 'Diagramma' })).toHaveCount(0);
});

test('sidebar: Diagrammi and Schema SQL fold, keep it after a reload, and the split is resizable', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const diagrams = page.getByRole('navigation', { name: 'Diagrammi' });
  const schema = page.getByRole('region', { name: 'Schema SQL' });
  // The + stays in the header, outside the scrolling list.
  await expect(diagrams.locator('.section-h').getByRole('button', { name: 'Nuovo diagramma' })).toBeVisible();
  await schema.getByRole('button', { name: 'Schema SQL' }).click();
  await expect(schema.getByLabel('Cerca oggetti')).toHaveCount(0);
  await diagrams.getByRole('button', { name: 'Diagrammi' }).click();
  await expect(diagrams.getByRole('button', { name: 'Tutte le tabelle' })).toHaveCount(0);
  await page.reload();
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.getByRole('navigation', { name: 'Diagrammi' }).getByRole('button', { name: 'Diagrammi' })).toHaveAttribute('aria-expanded', 'false');
  await page.getByRole('navigation', { name: 'Diagrammi' }).getByRole('button', { name: 'Diagrammi' }).click();
  await page.getByRole('region', { name: 'Schema SQL' }).getByRole('button', { name: 'Schema SQL' }).click();
  // Both open: the divider sets the height of Diagrammi, with the keyboard too.
  const split = page.getByRole('separator', { name: 'Altezza dei diagrammi' });
  const before = (await page.getByRole('navigation', { name: 'Diagrammi' }).boundingBox())!.height;
  await split.focus();
  await page.keyboard.press('ArrowDown');
  await expect.poll(async () => (await page.getByRole('navigation', { name: 'Diagrammi' }).boundingBox())!.height).toBeCloseTo(before + 16, 0);
});

test('opening a Project shows a loading status until the Project is there', async ({ page }) => {
  await boot(page, { openDelay: 700 });
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  const status = page.getByRole('status').filter({ hasText: 'Apertura del Progetto' });
  await expect(status).toBeVisible();
  await expect(status.locator('.spinner')).toBeVisible();
  await expect(page.locator('.app')).toHaveAttribute('aria-busy', 'true');
  // It starts below the top bar, so the window controls stay usable.
  expect((await status.boundingBox())!.y).toBeGreaterThanOrEqual(48);
  await expect(page.locator('.tnode')).toHaveCount(2);
  await expect(status).toHaveCount(0);
  await expect(page.locator('.app')).toHaveAttribute('aria-busy', 'false');
});

test('a Project that fails to open clears the loading status and shows the error', async ({ page }) => {
  await boot(page, { openDelay: 300, openError: 'open-schema.yaml non trovato' });
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Apertura del Progetto' })).toBeVisible();
  await expect(page.getByRole('alert')).toContainText('open-schema.yaml non trovato');
  await expect(page.getByRole('status').filter({ hasText: 'Apertura' })).toHaveCount(0);
  await expect(page.getByRole('button', { name: /Apri Progetto/ })).toBeEnabled();
});

test('creating a Project says so while it works', async ({ page }) => {
  await boot(page, { openDelay: 500 });
  await page.getByRole('button', { name: /Nuovo Progetto/ }).click();
  await page.getByRole('button', { name: 'Scegli la cartella…' }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Creazione del Progetto' })).toBeVisible();
  await expect(page.locator('.tnode')).toHaveCount(2);
});

test('New Project asks for the database: PostgreSQL is already selected and the others are listed only when offered', async ({ page }) => {
  await boot(page);
  await page.getByRole('button', { name: /Nuovo Progetto/ }).click();
  const d = page.getByRole('dialog', { name: 'Nuovo Progetto' });
  await expect(d.getByRole('radio')).toHaveCount(1);
  await expect(d.getByRole('radio', { name: 'PostgreSQL' })).toBeChecked();
  await d.getByRole('button', { name: 'Annulla' }).click();
  await expect(d).toHaveCount(0);
  expect((await calls(page)).some((c) => c.cmd === 'project_create')).toBe(false);
  await page.getByRole('button', { name: /Nuovo Progetto/ }).click();
  await d.getByRole('button', { name: 'Scegli la cartella…' }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  expect((await calls(page)).find((c) => c.cmd === 'project_create')?.args).toEqual({ path: '/tmp/progetto', name: 'progetto', dialect: 'postgres' });
  await expect(page.locator('.statusbar').getByText('PostgreSQL', { exact: true })).toBeVisible();
});

test('a Project is created for the chosen database, which is then shown', async ({ page }) => {
  await boot(page, { view: { ...VIEW, dialect: 'sqlite' }, dialects: [POSTGRES, SQLITE] });
  await page.getByRole('button', { name: /Nuovo Progetto/ }).click();
  await page.getByRole('radio', { name: 'SQLite' }).check();
  await page.getByRole('button', { name: 'Scegli la cartella…' }).click();
  await expect(page.locator('.statusbar').getByText('SQLite', { exact: true })).toBeVisible();
  expect((await calls(page)).find((c) => c.cmd === 'project_create')?.args).toMatchObject({ dialect: 'sqlite' });
});

test('zoomed out, tables become cards with their name; zoomed in, the rows come back', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const card = page.locator('.react-flow__node[data-id="store.orders"]');
  await expect(card.locator('.sk-in')).toHaveCount(0);
  const before = await card.evaluate((e) => [(e as HTMLElement).offsetWidth, (e as HTMLElement).offsetHeight]);
  const out = page.getByRole('button', { name: 'Riduci zoom' });
  while (Number.parseInt((await page.locator('.zoom-val').textContent())!) > 40) { await out.click(); await page.waitForTimeout(80); }
  await expect(card.locator('.sk-name')).toHaveText('orders');
  await expect(card.locator('.sk-name')).toBeVisible();
  await expect(card.getByText('customer_id')).toHaveCount(0);
  // The block keeps its place and size; the name is as big as text elsewhere in the app, not shrunk with the zoom.
  expect(await card.evaluate((e) => [(e as HTMLElement).offsetWidth, (e as HTMLElement).offsetHeight])).toEqual(before);
  expect((await card.locator('.sk-name').boundingBox())!.height).toBeGreaterThan(10);
  await expect(page.locator('.react-flow__edge')).toHaveCount(1); // the relation is still drawn
  await card.click();
  await expect(card.locator('.tnode')).toHaveClass(/sel/);
  const zin = page.getByRole('button', { name: 'Aumenta zoom' });
  while (Number.parseInt((await page.locator('.zoom-val').textContent())!) < 50) { await zin.click(); await page.waitForTimeout(80); }
  await expect(card.locator('.sk-in')).toHaveCount(0);
  await expect(card.getByText('customer_id')).toBeVisible();
});

test('a big Project opens at a readable zoom, not squeezed to fit', async ({ page }) => {
  await page.setViewportSize({ width: 1920, height: 1080 });
  await boot(page, { view: bigView(300) });
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await page.locator('.tnode').first().waitFor();
  await page.waitForTimeout(400);
  const scale = await page.evaluate(() => Number(/scale\(([\d.]+)\)/.exec(document.querySelector<HTMLElement>('.react-flow__viewport')!.style.transform)?.[1]));
  expect(scale).toBeGreaterThanOrEqual(0.44);
  // A table sits in the middle of the canvas, whole.
  const c = (await page.locator('.react-flow__pane').boundingBox())!;
  const hit = await page.evaluate(({ x, y }) => !!document.elementFromPoint(x, y)?.closest('.tnode'), { x: c.x + c.width / 2, y: c.y + c.height / 2 });
  expect(hit).toBe(true);
  // "Adatta alla vista" still shows everything.
  await page.getByRole('button', { name: 'Adatta alla vista' }).first().click();
  await page.waitForTimeout(400);
  const all = await page.evaluate(() => Number(/scale\(([\d.]+)\)/.exec(document.querySelector<HTMLElement>('.react-flow__viewport')!.style.transform)?.[1]));
  expect(all).toBeLessThan(scale);
});

test('the start screen lists the Projects opened before: open one, forget one', async ({ page }) => {
  await page.addInitScript(() => { if (!localStorage.getItem('recentProjects')) localStorage.setItem('recentProjects', JSON.stringify(['/work/shop', '/work/crm'])); });
  await boot(page);
  const list = page.getByRole('list', { name: 'Progetti recenti' });
  await expect(list.getByRole('listitem')).toHaveCount(2);
  await page.getByRole('button', { name: "Togli crm dall'elenco" }).click();
  await expect(list.getByRole('listitem')).toHaveCount(1);
  await page.getByRole('button', { name: 'Apri shop' }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  expect((await calls(page)).find((c) => c.cmd === 'project_open')?.args).toEqual({ path: '/work/shop' });
  expect(await page.evaluate(() => JSON.parse(localStorage.getItem('recentProjects')!))).toEqual(['/tmp/progetto', '/work/shop']);
});

test('a table of the sidebar is dragged into a diagram; the wheel scrolls up and down, Shift+wheel left and right, Ctrl+wheel zooms', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await newDiagramMenu(page);
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('Vendite');
  await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  await expect(page.locator('.tnode')).toHaveCount(0);

  const row = page.locator('.tree-row', { hasText: 'customer' });
  const rb = (await row.boundingBox())!;
  const cb = (await page.locator('.react-flow__pane').boundingBox())!;
  await page.mouse.move(rb.x + 20, rb.y + 10);
  await page.mouse.down();
  await page.mouse.move(cb.x + 300, cb.y + 200, { steps: 8 });
  await expect(page.locator('.drag-ghost')).toHaveText('customer');
  await page.mouse.up();
  await expect(page.locator('.drag-ghost')).toHaveCount(0);
  await expect(page.locator('.tnode')).toHaveCount(1);
  const add = (await ops(page)).find((o) => o.op === 'AddEntities') as unknown as { path: string; entities: { ref: string; x: number; y: number }[] };
  expect(add.path).toBe('diagrams/vendite.yaml');
  expect(add.entities.map((e) => e.ref)).toContain('public.customer');

  // Wheel: plain = vertical scroll, Shift = horizontal scroll, Ctrl = zoom.
  const vp = () => page.evaluate(() => /translate\((-?[\d.]+)px, (-?[\d.]+)px\) scale\(([\d.]+)\)/.exec(document.querySelector<HTMLElement>('.react-flow__viewport')!.style.transform)!.slice(1).map(Number));
  await page.mouse.move(cb.x + 600, cb.y + 400);
  const [x0, y0, z0] = await vp();
  await page.mouse.wheel(0, 100);
  await page.waitForTimeout(100);
  const [x1, y1, z1] = await vp();
  expect([x1, y1 < y0, z1]).toEqual([x0, true, z0]);
  await page.keyboard.down('Shift');
  await page.mouse.wheel(0, 100);
  await page.keyboard.up('Shift');
  await page.waitForTimeout(100);
  const [x2, y2, z2] = await vp();
  expect([x2 < x1, y2, z2]).toEqual([true, y1, z1]);
  await page.keyboard.down('Control');
  await page.mouse.wheel(0, -100);
  await page.keyboard.up('Control');
  await page.waitForTimeout(100);
  expect((await vp())[2]).toBeGreaterThan(z2); // wheel up with Ctrl zooms in
  await page.keyboard.down('Control');
  await page.mouse.wheel(0, 300);
  await page.keyboard.up('Control');
  await page.waitForTimeout(100);
  expect((await vp())[2]).toBeLessThan(z2); // and down zooms out
});

test('diagrams live in folders: create inside one, move by drag and drop or from the rename dialog', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const nav = page.getByRole('navigation', { name: 'Diagrammi' });
  const create = async (name: string, folder: string) => {
    await newDiagramMenu(page);
    await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill(name);
    await page.getByRole('dialog').getByRole('combobox', { name: 'Cartella' }).fill(folder);
    await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  };
  await create('Scans', 'shipments');
  await create('Contatti', 'masterdata');
  await create('Extentions', '');
  const created = (await ops(page)).filter((o) => o.op === 'CreateDiagram') as unknown as { path: string }[];
  expect(created.map((o) => o.path)).toEqual(['diagrams/shipments/scans.yaml', 'diagrams/masterdata/contatti.yaml', 'diagrams/extentions.yaml']);
  await expect(nav.getByText('shipments/')).toBeVisible();

  // A bad folder is refused before it reaches the core.
  await newDiagramMenu(page);
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('X');
  await page.getByRole('dialog').getByRole('combobox', { name: 'Cartella' }).fill('../etc');
  await expect(page.getByRole('dialog').getByRole('button', { name: 'Crea' })).toBeDisabled();
  await page.keyboard.press('Escape');

  // The "+" of a folder pre-fills it.
  await nav.getByRole('button', { name: 'Nuovo diagramma in shipments' }).click();
  await expect(page.getByRole('dialog').getByRole('combobox', { name: 'Cartella' })).toHaveValue('shipments');
  await page.keyboard.press('Escape');

  // Drag "Extentions" (root) into shipments/.
  const drag = async (name: string, target: ReturnType<typeof page.locator>) => {
    const from = (await nav.locator('.tree-row', { hasText: name }).boundingBox())!;
    const to = (await target.boundingBox())!;
    await page.mouse.move(from.x + 30, from.y + 8);
    await page.mouse.down();
    await page.mouse.move(to.x + 40, to.y + to.height / 2, { steps: 8 });
    await expect(page.locator('.drag-ghost')).toHaveText(name);
    await page.mouse.up();
  };
  await drag('Extentions', nav.locator('.tree-row', { hasText: 'Scans' }));
  const moves = (await ops(page)).filter((o) => o.op === 'RenameDiagram') as unknown as { path: string; new_path: string; name: string }[];
  expect(moves.at(-1)).toMatchObject({ path: 'diagrams/extentions.yaml', new_path: 'diagrams/shipments/extentions.yaml', name: 'Extentions' });
  await expect(nav.locator('[data-drop-folder="shipments"] .tree-row')).toHaveCount(2);

  // Drag it out again, onto the root, with "Tutte le tabelle" as the target.
  await drag('Extentions', nav.locator('.tree-row', { hasText: 'Tutte le tabelle' }));
  expect((await ops(page)).filter((o) => o.op === 'RenameDiagram').at(-1)).toMatchObject({ path: 'diagrams/shipments/extentions.yaml', new_path: 'diagrams/extentions.yaml' });

  // The rename dialog moves too.
  await nav.getByRole('button', { name: 'Rinomina Contatti' }).click();
  await page.getByRole('dialog').getByRole('combobox', { name: 'Cartella' }).fill('erp');
  await page.getByRole('dialog').getByRole('button', { name: 'Salva' }).click();
  expect((await ops(page)).filter((o) => o.op === 'RenameDiagram').at(-1)).toMatchObject({ path: 'diagrams/masterdata/contatti.yaml', new_path: 'diagrams/erp/contatti.yaml' });
  await expect(nav.getByText('masterdata/')).toHaveCount(0); // an emptied folder disappears
  await expect(nav.getByText('erp/')).toBeVisible();
});

test('folder context menu: rename a folder and empty it into the root', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const nav = page.getByRole('navigation', { name: 'Diagrammi' });
  for (const [name, folder] of [['Scans', 'shipments'], ['Labels', 'shipments']]) {
    await newDiagramMenu(page);
    await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill(name);
    await page.getByRole('dialog').getByRole('combobox', { name: 'Cartella' }).fill(folder);
    await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  }
  const renames = async () => (await ops(page)).filter((o) => o.op === 'RenameDiagram') as unknown as { path: string; new_path: string }[];

  await nav.getByText('shipments/').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Rinomina cartella…' }).click();
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome della cartella' }).fill('logistica');
  await page.getByRole('dialog').getByRole('button', { name: 'Salva' }).click();
  expect((await renames()).map((o) => [o.path, o.new_path]).sort()).toEqual([
    ['diagrams/shipments/labels.yaml', 'diagrams/logistica/labels.yaml'], ['diagrams/shipments/scans.yaml', 'diagrams/logistica/scans.yaml']]);
  await expect(nav.getByText('logistica/')).toBeVisible();
  await expect(nav.getByText('shipments/')).toHaveCount(0);

  await nav.getByText('logistica/').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Sposta nella radice' }).click();
  expect((await renames()).slice(-2).map((o) => o.new_path).sort()).toEqual(['diagrams/labels.yaml', 'diagrams/scans.yaml']);
  await expect(nav.getByText('logistica/')).toHaveCount(0);
});

test('"+" of Diagrammi offers a new diagram or a new folder; the folder appears with its first diagram', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await newDiagramMenu(page, 'Nuova cartella…');
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome della cartella' }).fill('../x');
  await expect(page.getByRole('dialog').getByRole('button', { name: 'Continua' })).toBeDisabled();
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome della cartella' }).fill('vendite');
  await page.getByRole('dialog').getByRole('button', { name: 'Continua' }).click();
  // The next dialog is the new diagram, with the folder filled in.
  await expect(page.getByRole('dialog').getByRole('combobox', { name: 'Cartella' })).toHaveValue('vendite');
  await page.getByRole('dialog').getByRole('textbox', { name: 'Nome' }).fill('Ordini');
  await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  expect((await ops(page)).find((o) => o.op === 'CreateDiagram')).toMatchObject({ path: 'diagrams/vendite/ordini.yaml' });
  await expect(page.getByRole('navigation', { name: 'Diagrammi' }).getByText('vendite/')).toBeVisible();
});

test('the diagram has its tools on the left and the zoom in the bottom left corner', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const tools = page.getByRole('toolbar', { name: 'Strumenti' });
  for (const name of ['Tabella', 'Nota', 'Disponi', 'Vista']) await expect(tools.getByRole('button', { name, exact: true })).toBeVisible();
  const zoom = page.getByRole('group', { name: 'Zoom' });
  await expect(zoom).toContainText('%');
  const before = await zoom.locator('.zoom-val').textContent();
  await zoom.getByRole('button', { name: 'Aumenta zoom' }).click();
  await expect(zoom.locator('.zoom-val')).not.toHaveText(before!);
  // The legend lives in the Vista menu now.
  await tools.getByRole('button', { name: 'Vista', exact: true }).click();
  await expect(page.getByRole('menu', { name: 'Vista' })).toContainText('chiave primaria');
});
