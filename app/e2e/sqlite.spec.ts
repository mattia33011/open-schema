import { expect, test, type Page } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { POSTGRES, SQLITE } from '../src/e2e/dialects';
import type { Column, Constraint, ProjectView, Table } from '../src/api/bindings';

const col = (name: string, data_type: string, extra: Partial<Column> = {}): Column => ({ name, data_type, not_null: false, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [], ...extra });
const pkey = (table: string, native_options: string[] = []): Constraint => ({ name: `${table}_pkey`, kind: { PrimaryKey: { columns: ['id'] } }, native_options, annotations: [] });
const name = (n: string) => ({ schema: 'main', name: n });
const author: Table = {
  name: name('author'), columns: [col('id', 'INTEGER'), col('name', 'TEXT', { collation: 'NOCASE', native_options: ['ON CONFLICT REPLACE'], not_null: true })],
  constraints: [pkey('author', ['AUTOINCREMENT'])], foreign_keys: [], indexes: [], comment: 'Who writes', owner: null, annotations: [],
};
const book: Table = {
  name: name('book'), columns: [col('id', 'INTEGER'), col('author_id', 'INTEGER'), col('note', '')], constraints: [pkey('book')], native_options: ['STRICT', 'WITHOUT ROWID'],
  foreign_keys: [{ name: 'book_author_id_fkey', columns: ['author_id'], ref_table: author.name, ref_columns: ['id'], on_delete: 'NoAction', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] }],
  indexes: [], comment: null, owner: null, annotations: [],
};
const VIEW: ProjectView = {
  root: '/tmp/books', name: 'books', dialect: 'sqlite', tables: [author, book], objects: [{ kind: 'view', name: name('v_books'), file: 'schema/main/views/v_books.sql' }],
  diagrams: {}, issues: [], review: [{ target: { kind: 'Column', table: author.name, name: 'name' }, change: 'Modified', mark: { from: 'mcp:claude-code', at: '2026-12-01T10:00:00Z' }, before: null, after: null }],
  can_undo: false, can_redo: false,
};

type Call = { cmd: string; args: { ops?: { kind: string }[]; dialect?: string } };
const calls = (page: Page) => page.evaluate(() => (window as unknown as { __OPEN_SCHEMA_E2E__: { calls: Call[] } }).__OPEN_SCHEMA_E2E__.calls);
async function boot(page: Page, view: ProjectView) {
  await page.addInitScript((state) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = state; },
    { view, calls: [], dialects: [POSTGRES, SQLITE], usages: view.objects.map((o) => ({ kind: o.kind, object: `main.${o.name!.name}`, detail: '', exact: true })) });
  await page.goto('/');
}
/** The name PostgreSQL's tables have in front, and SQLite's never show. */
const noSchema = async (page: Page) => expect(page.locator('body')).not.toContainText('main.');

test('a new SQLite Project: the edits of the app are the ones the core saves and reopens', async ({ page }) => {
  await boot(page, { ...VIEW, tables: [], objects: [], review: [] });
  await page.getByRole('button', { name: /Nuovo Progetto/ }).click();
  await page.getByRole('radio', { name: 'SQLite' }).check();
  await page.getByRole('button', { name: 'Scegli la cartella…' }).click();
  await page.getByRole('button', { name: 'Nuova tabella', exact: true }).first().click();
  const insp = page.getByRole('complementary', { name: 'Proprietà tabella' });
  const set = async (label: string, value: string) => { await insp.getByLabel(label, { exact: true }).fill(value); await insp.getByLabel(label, { exact: true }).press('Enter'); };
  await set('Nome tabella', 'a name that is longer than the 63 bytes of PostgreSQL, which SQLite takes');
  await set('Nome tabella', 'Author');
  await set('Commento tabella', 'Who writes');
  await expect(insp.getByRole('combobox', { name: 'Schema' })).toHaveCount(0);
  await insp.getByRole('button', { name: 'Aggiungi colonna' }).click();
  await expect(insp.getByLabel('Tipo colonna')).toHaveValue('TEXT');
  await set('Tipo colonna', 'REAL');
  await insp.getByRole('button', { name: 'Altro su colonna' }).click();
  await expect(insp.getByText('Numerazione automatica')).toHaveCount(0);
  await set('Default colonna', '1.5');
  await set('Nome colonna colonna', 'Birth Year');
  expect(await page.locator('datalist option').evaluateAll((o) => o.map((x) => (x as HTMLOptionElement).value))).toEqual(['INTEGER', 'TEXT', 'REAL', 'BLOB', 'NUMERIC']);
  await insp.getByRole('button', { name: 'Altre azioni' }).click();
  await page.getByRole('menuitem', { name: 'Documentazione' }).click();
  await set('Descrizione id', 'Given by SQLite');
  await noSchema(page);
  const all = await calls(page);
  expect(all.find((c) => c.cmd === 'project_create')?.args.dialect).toBe('sqlite');
  // crates/core/tests/sqlite.rs applies the same edits to a real Project.
  const sent = all.filter((c) => c.cmd === 'model_apply').flatMap((c) => c.args.ops!).filter((o) => o.kind === 'Model');
  expect(sent).toEqual(JSON.parse(readFileSync('../crates/core/tests/data/sqlite_app_edits.json', 'utf8')));
});

test('an existing SQLite Project: its options are shown, and names have no schema anywhere', async ({ page }) => {
  await boot(page, VIEW);
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  const tree = page.getByRole('region', { name: 'Schema SQL' });
  await expect(tree.getByRole('button', { name: /^Tabelle/ })).toBeVisible();
  await expect(tree.getByRole('button', { name: /^Viste/ })).toBeVisible();
  // Options: the table's, a column's, a constraint's.
  await tree.getByRole('button', { name: 'book' }).click();
  const insp = page.getByRole('complementary', { name: 'Proprietà tabella' });
  await expect(insp.getByRole('group', { name: 'Opzioni della tabella' })).toHaveText('STRICTWITHOUT ROWID');
  await expect(insp.getByRole('button', { name: 'Relazione book_author_id_fkey' })).toContainText('author_id → author');
  await insp.getByRole('button', { name: 'Usato da' }).click();
  await expect(insp.getByText('v_books', { exact: true })).toBeVisible();
  await noSchema(page);
  await tree.getByRole('button', { name: 'author' }).click();
  await insp.getByRole('button', { name: 'Altro su name' }).click();
  await expect(insp.getByRole('group', { name: 'Opzioni di name' })).toHaveText('COLLATE NOCASEON CONFLICT REPLACE');
  await insp.getByRole('button', { name: 'Vincoli' }).click();
  await expect(insp.getByText('AUTOINCREMENT')).toBeVisible();
  await expect(insp.locator('input[value="AUTOINCREMENT"]')).toHaveCount(0);
  // Search.
  await page.keyboard.press('Escape');
  await page.keyboard.press('ControlOrMeta+k');
  await page.getByLabel('Cerca tabelle e colonne').fill('author');
  await expect(page.getByRole('option')).toHaveText(['author', 'book.author_id']);
  await page.keyboard.press('Enter');
  // Delete says what else changes, without the schema.
  await insp.getByRole('button', { name: 'Altre azioni' }).click();
  await page.getByRole('menuitem', { name: 'Elimina tabella' }).click();
  await expect(page.getByRole('dialog', { name: 'Eliminare author?' })).toContainText('chiavi esterne di book');
  await page.getByRole('dialog').getByRole('button', { name: 'Annulla' }).click();
  // Documentation.
  await page.getByRole('tab', { name: 'Documentazione' }).click();
  await expect(page.getByRole('article', { name: 'Documentazione author' })).toBeVisible();
  await noSchema(page);
});

test('no import of SQL from other databases into a SQLite Project', async ({ page }) => {
  await boot(page, VIEW);
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  await page.evaluate(() => {
    const data = new DataTransfer();
    data.setData('text/plain', 'CREATE TABLE x (id int);');
    document.dispatchEvent(new ClipboardEvent('paste', { clipboardData: data, bubbles: true }));
  });
  await page.locator('.topbar').getByRole('button', { name: 'Altre azioni' }).click();
  await expect(page.getByRole('menuitem', { name: 'Esporta' })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Importa DDL…' })).toHaveCount(0);
  expect((await calls(page)).some((c) => c.cmd === 'import_convert')).toBe(false);
});
