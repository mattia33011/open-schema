import { expect, test, type Page } from '@playwright/test';
import type { ProjectView, Table } from '../src/api/bindings';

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
const pane = (page: Page) => page.locator('.react-flow__pane').click({ position: { x: 20, y: 20 } });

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
  expect((await calls(page)).map((c) => c.cmd)).toEqual(['plugin:dialog|open']);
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
  await page.getByRole('button', { name: 'DDL completo' }).click();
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
  await page.getByRole('button', { name: 'Importa', exact: true }).click();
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
  await page.getByRole('button', { name: 'Importa', exact: true }).click();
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
  await page.getByRole('button', { name: 'Importa', exact: true }).click();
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
  await page.getByRole('button', { name: 'Importa', exact: true }).click();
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
  await nav.getByRole('button', { name: 'Nuovo diagramma' }).click();
  await page.getByRole('dialog').getByRole('textbox').fill('Vendite');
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
  await nav.getByRole('button', { name: 'Nuovo diagramma' }).click();
  await page.getByRole('dialog').getByRole('textbox').fill('vendite');
  await expect(page.getByRole('dialog').getByRole('alert')).toContainText('Esiste già');
  await page.keyboard.press('Escape');
  await nav.getByRole('button', { name: 'Rinomina Vendite' }).click();
  await page.getByRole('dialog').getByRole('textbox').fill('Ordini');
  await page.getByRole('dialog').getByRole('button', { name: 'Rinomina' }).click();
  await expect(nav.getByRole('button', { name: 'Ordini', exact: true })).toBeVisible();
  await nav.getByRole('button', { name: 'Elimina Ordini' }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Elimina diagramma' }).click();
  await expect(nav.getByRole('button', { name: 'Ordini', exact: true })).toHaveCount(0);
  await expect(nav.getByRole('button', { name: 'Tutte le tabelle' })).toHaveAttribute('aria-current', 'true');
  await expect(page.locator('.tnode')).toHaveCount(3);
});

test('notes, areas and the show mode on a diagram', async ({ page }) => {
  await boot(page);
  await openProject(page);
  // Show mode: names only hides the columns.
  await page.getByRole('radio', { name: 'Nomi' }).click();
  await expect(page.locator('.tnode .trow')).toHaveCount(0);
  await page.getByRole('radio', { name: 'Chiavi' }).click();
  await expect(page.locator('.tnode').first().locator('.trow')).toHaveCount(1);
  await page.getByRole('radio', { name: 'Colonne' }).click();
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
  await page.getByRole('dialog').getByRole('textbox').fill('Vendite');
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
    await page.getByRole('button', { name: 'Esporta' }).click();
    await page.getByRole('menuitem', { name: item }).click();
    await expect(page.getByRole('status')).toContainText(`/tmp/export.${ext}`);
  }
  const exports = (await calls(page)).filter((c) => c.cmd === 'export_diagram').map((c) => c.args as unknown as { name: string; pngBase64: string | null; svg: string | null });
  expect(exports[0].pngBase64).toMatch(/^data:image\/png;base64,/);
  expect(exports[1].svg).toContain('<svg');
  expect(exports[1].svg).toContain('customer');
});



const ISSUES = [
  { severity: 'Error', code: 'unknown-type', message: 'datetime non è un tipo PostgreSQL: usa timestamptz', file: null, line: null, object: 'public.customer.email', fix: 'timestamptz' },
  { severity: 'Warning', code: 'no-primary-key', message: 'Tabella senza chiave primaria', file: null, line: null, object: 'public.customer', fix: null },
];

test('the inspector shows problems with fixes, usages, and asks before a rename that leaves views behind', async ({ page }) => {
  await boot(page, { view: { ...VIEW, issues: ISSUES }, usages: [{ kind: 'view', object: 'store.v_totals', detail: '', exact: true }, { kind: 'fk-in', object: 'store.orders', detail: 'orders_customer_id_fkey', exact: true }] });
  await openProject(page);
  await page.getByRole('button', { name: 'customer', exact: true }).click();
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

test('annotations of a table and of a column are edited from the inspector', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  const box = page.getByRole('region', { name: 'Annotazioni' });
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
  const nav = page.getByRole('navigation', { name: 'Diagrammi' });
  await nav.getByRole('button', { name: 'Nuovo diagramma' }).click();
  await page.getByRole('dialog').getByRole('textbox').fill('Clienti');
  await page.getByRole('dialog').getByRole('button', { name: 'Crea' }).click();
  await page.getByRole('button', { name: 'customer', exact: true }).click();
  const region = page.getByRole('region', { name: 'Nel diagramma' });
  await region.getByRole('button', { name: 'Aggiungi al diagramma' }).click();
  await expect(page.locator('.tnode')).toHaveCount(1);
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

test('the inspector documentation tab links to related tables', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.getByRole('button', { name: 'orders', exact: true }).click();
  await page.getByRole('tablist', { name: 'Pannello' }).getByRole('tab', { name: 'Documentazione' }).click();
  const chips = page.getByLabel('Collegata a');
  await chips.getByRole('button', { name: 'public.customer' }).click();
  await expect(page.locator('.insp-h')).toContainText('public.customer');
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
  const nav = page.getByRole('navigation', { name: 'Diagrammi' });
  await nav.getByRole('button', { name: 'Nuovo diagramma' }).click();
  await page.getByRole('dialog').getByRole('textbox').fill('X');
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
  await page.getByRole('button', { name: 'Esporta' }).click();
  await page.getByRole('menuitem', { name: 'Immagine SVG' }).click();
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

test('agent activity: diff, accept, restore, accept all; the feed goes when empty', async ({ page }) => {
  await boot(page, { view: { ...VIEW, review: reviewItems } });
  await openProject(page);
  const feed = page.getByRole('region', { name: "Attività dell'agente" });
  await expect(feed).toBeVisible();
  await expect(feed.locator('.origin', { hasText: 'AI · claude-code' })).toBeVisible();
  // Filter by origin: only deletions (no origin), then all again.
  await feed.getByRole('tab', { name: '—' }).click();
  await expect(feed.getByText('public.customer.coupon')).toHaveCount(0);
  await feed.getByRole('tab', { name: 'Tutte' }).click();
  await expect(feed.getByText('aggiunta')).toBeVisible();
  await expect(page.locator('.tnode', { hasText: 'customer' }).locator('.ai-badge')).toBeVisible();
  await feed.getByRole('button', { name: 'Differenze di store.legacy' }).click();
  await expect(feed.getByLabel('Prima')).toContainText('CREATE TABLE store.legacy');
  await feed.getByRole('button', { name: 'Ripristina' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Reject', targets: [reviewItems[1].target] });
  await expect(feed.getByText('store.legacy')).toHaveCount(0);
  await feed.getByRole('button', { name: 'Accetta tutto' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Accept', targets: [reviewItems[0].target] });
  await expect(feed).toHaveCount(0);
  await expect(page.locator('.ai-badge')).toHaveCount(0);
});

test('no feed without changes to review', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await expect(page.getByRole('region', { name: "Attività dell'agente" })).toHaveCount(0);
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
  await page.getByRole('button', { name: 'Collega coding agent' }).click();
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
  const term = page.getByRole('region', { name: 'Terminale' });
  await expect(term.getByRole('tab', { name: /Claude Code/ })).toHaveAttribute('aria-selected', 'true');
  await expect(term.getByRole('tab')).toHaveCount(1);
  await expect(page.locator('.workspace.dock-right.term-on')).toBeVisible();
  await expect.poll(async () => (await calls(page)).filter((c) => c.cmd === 'term_open').map((c) => (c.args as unknown as { launch: string | null }).launch)).toContain('claude');
  await expect(dlg.getByText('.mcp.json, AGENTS.md')).toBeVisible();
  const apply = (await calls(page)).find((c) => c.cmd === 'agents_apply')!.args as unknown as { ids: string[]; unlink: boolean; preview: unknown[] };
  expect(apply).toEqual({ ids: ['claude', 'codex'], unlink: false, preview });
  await dlg.getByRole('button', { name: 'Fatto' }).click();
  await expect(dlg).toHaveCount(0);
});

test('scollega previews the removal first', async ({ page }) => {
  await boot(page, { agents, preview: [{ path: '.codex/config.toml', before: 'x', after: null, error: null }] });
  await openProject(page);
  await page.getByRole('button', { name: 'Collega coding agent' }).click();
  await page.getByRole('button', { name: 'Scollega…' }).click();
  await expect(page.getByText('eliminato')).toBeVisible();
  await page.getByRole('dialog').getByRole('button', { name: 'Scollega', exact: true }).click();
  await expect.poll(async () => ((await calls(page)).find((c) => c.cmd === 'agents_apply')?.args as unknown as { unlink: boolean })?.unlink).toBe(true);
});

test('terminal: closed by default, tabs, agents, dock, hide keeps the shells', async ({ page }) => {
  await boot(page, { agents });
  await openProject(page);
  const panel = page.getByRole('region', { name: 'Terminale' });
  await expect(panel).toHaveCount(0);
  await page.getByRole('button', { name: 'Terminale' }).click();
  await expect(panel).toBeVisible();
  await expect(panel.locator('.xterm')).toBeVisible();
  await expect(panel.locator('.xterm-rows, canvas').first()).toBeAttached();
  await panel.getByRole('button', { name: 'Nuovo terminale' }).click();
  await expect(panel.getByRole('tab')).toHaveCount(2);
  await panel.getByRole('button', { name: 'Avvia agente…' }).click();
  await expect(page.getByRole('menuitem', { name: 'Codex' })).toHaveCount(0); // not on the PATH
  await page.getByRole('menuitem', { name: 'Claude Code' }).click();
  await expect(panel.getByRole('tab', { name: /Claude Code/ })).toHaveAttribute('aria-selected', 'true');
  // Shells alive = opened − closed (the dev server's StrictMode mounts each tab twice).
  const live = async () => { const c = await calls(page); return c.filter((x) => x.cmd === 'term_open').length - c.filter((x) => x.cmd === 'term_close').length; };
  await expect.poll(live).toBe(3);
  expect((await calls(page)).filter((c) => c.cmd === 'term_open').map((c) => (c.args as unknown as { launch: string | null }).launch)).toContain('claude');
  await panel.getByRole('button', { name: 'Sposta a destra' }).click();
  await expect(page.locator('.workspace.dock-right')).toBeVisible();
  await panel.getByRole('button', { name: 'Chiudi Claude Code' }).click();
  await expect.poll(live).toBe(2);
  await panel.getByRole('button', { name: 'Nascondi terminale' }).click();
  await expect(panel).toBeHidden();
  await page.getByRole('button', { name: 'Terminale' }).click();
  await expect(panel.getByRole('tab')).toHaveCount(2);
  expect(await live()).toBe(2);
});

test('rifiuta tutto rejects what the origin filter shows', async ({ page }) => {
  await boot(page, { view: { ...VIEW, review: reviewItems } });
  await openProject(page);
  const feed = page.getByRole('region', { name: "Attività dell'agente" });
  await feed.getByRole('tab', { name: 'AI · claude-code' }).click();
  await feed.getByRole('button', { name: 'Rifiuta tutto' }).click();
  await expect.poll(async () => (await ops(page)).at(-1)).toEqual({ kind: 'Review', op: 'Reject', targets: [reviewItems[0].target] });
  // Its origin is gone: the filter falls back to everything.
  await expect(feed.getByText('store.legacy')).toBeVisible();
});

test('panels resize with the mouse and keep their size', async ({ page }) => {
  await boot(page, { view: { ...VIEW, review: reviewItems } });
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
  const feed0 = await width('.feed');
  await drag('Larghezza della colonna destra', -60);
  expect(await width('.feed')).toBe(feed0 + 60);
  await page.getByRole('separator', { name: 'Larghezza della colonna destra' }).focus();
  await page.keyboard.press('ArrowLeft');
  expect(await width('.feed')).toBe(feed0 + 76);
  await page.locator('.sidebar').getByRole('button', { name: 'customer', exact: true }).click();
  const insp0 = await width('.inspector');
  await drag('Larghezza del pannello proprietà', -50);
  expect(await width('.inspector')).toBe(insp0 + 50);
  await page.getByRole('button', { name: 'Terminale' }).click();
  const h = () => page.locator('.term-panel').evaluate((e) => e.getBoundingClientRect().height);
  const h0 = await h();
  await drag("Altezza del terminale", 0, -80);
  expect(await h()).toBe(h0 + 80);
  // Terminal on the right, under the feed: the split between them moves too.
  await page.getByRole('region', { name: 'Terminale' }).getByRole('button', { name: 'Sposta a destra' }).click();
  const fh = () => page.locator('.feed').evaluate((e) => e.getBoundingClientRect().height);
  const f0 = await fh();
  await drag("Altezza dell'attività dell'agente", 0, 70);
  expect(await fh()).toBe(f0 + 70);
  await page.reload();
  await openProject(page);
  expect(await width('.sidebar')).toBe(170);
  expect(await width('.feed')).toBe(feed0 + 76);
});

test('an agent already connected can still be started from Collega', async ({ page }) => {
  await boot(page, { agents, preview: [] });
  await openProject(page);
  await page.getByRole('button', { name: 'Collega coding agent' }).click();
  await page.getByRole('button', { name: 'Anteprima' }).click();
  await expect(page.getByText('Niente da cambiare.')).toBeVisible();
  await page.getByRole('button', { name: 'Avvia' }).click();
  await expect(page.getByRole('region', { name: 'Terminale' }).getByRole('tab', { name: /Claude Code/ })).toBeVisible();
});

// ---- Milestone 4.5: Cardinality, right-click menus, pop-over styles, Select, Analizza ----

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
  await page.getByRole('dialog').getByRole('textbox').fill('Rivedere');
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

test('Aspetto: theme and pop-over style are chosen from a menu and remembered', async ({ page }) => {
  await boot(page);
  await openProject(page);
  const root = page.locator('html');
  await expect(root).not.toHaveAttribute('data-pop');
  await page.getByRole('button', { name: 'Aspetto' }).click();
  await page.getByRole('menuitemradio', { name: 'Menu Liquid' }).click();
  await expect(root).toHaveAttribute('data-pop', 'liquid');
  // Menus, dialogs and the edge tooltip turn to glass.
  await page.getByRole('button', { name: 'Aspetto' }).click();
  const menu = page.getByRole('menu', { name: 'Aspetto' });
  expect(await menu.evaluate((e) => getComputedStyle(e).backdropFilter)).toContain('blur');
  await menu.getByRole('menuitemradio', { name: 'Tema chiaro' }).click();
  await expect(root).toHaveAttribute('data-theme', 'light');
  await page.getByRole('button', { name: 'DDL completo' }).click();
  expect(await page.locator('.dialog').evaluate((e) => getComputedStyle(e).backdropFilter)).toContain('blur');
  await page.getByRole('button', { name: 'Chiudi' }).last().click();
  await page.reload();
  await expect(root).toHaveAttribute('data-pop', 'liquid');
  await expect(root).toHaveAttribute('data-theme', 'light');
  await page.getByRole('button', { name: 'Aspetto' }).click();
  await page.getByRole('menuitemradio', { name: 'Menu opachi' }).click();
  await expect(root).not.toHaveAttribute('data-pop');
});

test('the app drop-down lists work with the keyboard', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.locator('.tnode', { hasText: 'orders' }).click();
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
  const analyze = page.getByRole('group', { name: 'Analizza' });
  await expect(analyze.getByRole('button', { name: 'Analizza' })).toHaveAttribute('title', /Claude Code.*del Progetto/);
  // Codex is linked but not installed: not offered.
  await analyze.getByRole('button', { name: "Scegli l'agent per l'analisi" }).click();
  await expect(page.getByRole('menuitemradio')).toHaveText(['Claude Code', 'Gemini CLI']);
  await page.getByRole('menuitemradio', { name: 'Gemini CLI' }).click();
  const panel = page.getByRole('region', { name: 'Terminale' });
  await expect(panel.getByRole('tab', { name: /Analisi · Gemini CLI/ })).toBeVisible();
  const opened = async () => (await calls(page)).filter((c) => c.cmd === 'term_open').map((c) => c.args as unknown as { launch: string; analyze: string[] | null });
  await expect.poll(async () => (await opened()).at(-1)).toEqual(expect.objectContaining({ launch: 'gemini', analyze: [] }));
  // The last agent used is remembered; one table from its menu.
  await expect(analyze.getByRole('button', { name: 'Analizza' })).toHaveAttribute('title', /Gemini CLI/);
  await page.locator('.react-flow__node[data-id="store.orders"] .tnode').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Analizza questa tabella' }).click();
  await expect.poll(async () => (await opened()).at(-1)?.analyze).toEqual(['store.orders']);
  await page.locator('.react-flow__pane').click({ button: 'right', position: { x: 300, y: 500 } });
  await expect(page.getByRole('menuitem', { name: 'Analizza il Progetto' })).toBeVisible();
  await page.keyboard.press('Escape');
  // On a diagram: only its tables; an empty diagram is refused (empty = whole Project).
  await page.getByRole('navigation', { name: 'Diagrammi' }).getByRole('button', { name: 'Vendite', exact: true }).click();
  await analyze.getByRole('button', { name: 'Analizza' }).click();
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
  await expect(page.getByRole('group', { name: 'Analizza' })).toHaveCount(0);
});

test('Analizza: a linked agent that is not installed leaves the button disabled', async ({ page }) => {
  await boot(page, { agents }); // codex is linked but not on the PATH
  await openProject(page);
  await expect(page.getByRole('group', { name: 'Analizza' }).getByRole('button', { name: 'Analizza' })).toBeDisabled();
  await page.locator('.react-flow__node[data-id="store.orders"] .tnode').click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Analizza questa tabella' })).toHaveCount(0);
});

test('keys typed in a drop-down list or a menu are not canvas shortcuts; Tab closes a menu', async ({ page }) => {
  await boot(page);
  await openProject(page);
  await page.locator('.react-flow__node[data-id="store.orders"] .tnode').click();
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
  await expect(page.getByRole('status').filter({ hasText: 'Creazione del Progetto' })).toBeVisible();
  await expect(page.locator('.tnode')).toHaveCount(2);
});
