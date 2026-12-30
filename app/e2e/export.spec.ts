import { expect, test } from '@playwright/test';
import { execSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import type { ExportDoc, Table } from '../src/api/bindings';

const HOSTILE = '</script><img src=x onerror="window.pwned=1"> {{x}} ${y}';
const col = (name: string) => ({ name, data_type: 'bigint', not_null: false, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] });
const users: Table = { name: { schema: 'public', name: 'users' }, columns: [{ ...col('id'), comment: HOSTILE }], constraints: [], foreign_keys: [], indexes: [], comment: HOSTILE, owner: null, annotations: [] };
const orders: Table = {
  name: { schema: 'public', name: 'orders' }, columns: [col('id'), col('user_id')], constraints: [], indexes: [], comment: 'Ordini', owner: null, annotations: [],
  foreign_keys: [{ name: 'fk', columns: ['user_id'], ref_table: users.name, ref_columns: ['id'], on_delete: 'Cascade', on_update: 'NoAction', match_full: false, deferrable: false, initially_deferred: false, not_valid: false, annotations: [] }],
};
const DOC: ExportDoc = {
  name: 'shop', lang: 'it', tables: [users, orders], views: { 'public.users': ['public.v_users'] },
  diagrams: { 'diagrams/main.yaml': { diagram: 'Principale', show: 'columns', areas: [], notes: [{ text: HOSTILE, x: 0, y: 300, color: null, attach: null, ai: null }], entities: [{ ref: 'public.users', x: 0, y: 0, color: null, columns: null, ai: null }, { ref: 'public.orders', x: 400, y: 0, color: null, columns: null, ai: null }] } },
};

async function load(page: import('@playwright/test').Page, doc: ExportDoc, hash = '') {
  if (!existsSync('dist-export/export.html')) execSync('npm run build:export', { stdio: 'inherit' });
  const json = JSON.stringify(doc).replace(/[<>&\u2028\u2029]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`);
  const file = `test-results/export/${test.info().parallelIndex}.html`; // tests run side by side
  const slot = '<script id="os-data" type="application/json"></script>';
  mkdirSync('test-results/export', { recursive: true });
  writeFileSync(file, readFileSync('dist-export/export.html', 'utf8').replace(slot, () => slot.replace('></script>', `>${json}</script>`)));
  await page.goto(`file://${process.cwd()}/${file}${hash}`);
}

test('without a diagram file the export still offers "Tutte le tabelle"', async ({ page }) => {
  await load(page, { ...DOC, diagrams: {} });
  await page.getByRole('link', { name: 'Diagrammi' }).click();
  await page.getByRole('link', { name: 'Tutte le tabelle' }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
});

test('the exported page speaks the language of who exported it', async ({ page }) => {
  for (const [lang, diagrams] of [['de', 'Diagramme'], ['en', 'Diagrams'], ['nl', 'Diagrammen']]) {
    await load(page, { ...DOC, lang });
    await page.reload(); // the same address: only the file changed
    await expect(page.getByRole('link', { name: diagrams, exact: true })).toBeVisible();
    await expect(page.locator('html')).toHaveAttribute('lang', lang);
  }
});

test('the exported page: read-only documentation and diagram, hostile text stays text', async ({ page }) => {
  if (!existsSync('dist-export/export.html')) execSync('npm run build:export', { stdio: 'inherit' });
  const json = JSON.stringify(DOC).replace(/[<>&\u2028\u2029]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`);
  const slot = '<script id="os-data" type="application/json"></script>';
  mkdirSync('test-results/export', { recursive: true });
  writeFileSync('test-results/export/export.html', readFileSync('dist-export/export.html', 'utf8').replace(slot, () => slot.replace('></script>', `>${json}</script>`)));
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.goto(`file://${process.cwd()}/test-results/export/export.html`);
  await expect(page.getByRole('heading', { name: 'users' })).toBeVisible();
  await expect(page.getByText(HOSTILE).first()).toBeVisible();
  expect(await page.locator('img').count()).toBe(0);
  expect(await page.evaluate(() => (window as unknown as { pwned?: number }).pwned)).toBeUndefined();
  await expect(page.locator('textarea, input.doc-edit, [contenteditable]')).toHaveCount(0);
  await expect(page.getByText('public.v_users')).toBeVisible();
  await page.getByRole('link', { name: 'Diagrammi' }).click();
  await page.getByRole('link', { name: 'Principale' }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
  await expect(page.locator('.note-text')).toHaveText(HOSTILE);
  await page.locator('.tnode', { hasText: 'orders' }).click();
  await expect(page).toHaveURL(/#\/doc\/public\.orders$/);
  await expect(page.getByRole('heading', { name: 'orders' })).toBeVisible();
  expect(errors).toEqual([]);
});

test('one diagram exported alone: explorable on top, the documentation of its tables below, a click goes to the table', async ({ page }) => {
  await page.setViewportSize({ width: 1300, height: 800 });
  const doc: ExportDoc = { ...DOC, single: 'diagrams/main.yaml', views: {} };
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await load(page, doc);
  await expect(page.locator('.tnode')).toHaveCount(2);
  const sec = (name: string) => page.getByRole('region', { name: `Tabella public.${name}` });
  await expect(sec('users')).toHaveCount(1);
  await expect(sec('orders')).toHaveCount(1);
  expect(await page.getByRole('link', { name: 'Diagrammi' }).count()).toBe(0); // no multi-page navigation

  // Zoom with the controls, like in the app.
  const scale = () => page.evaluate(() => Number(/scale\(([\d.]+)\)/.exec(document.querySelector<HTMLElement>('.react-flow__viewport')!.style.transform)![1]));
  const z0 = await scale();
  await page.getByRole('button', { name: /zoom in/i }).click();
  await expect.poll(scale).toBeGreaterThan(z0);

  // Click a table of the diagram: its documentation scrolls into view.
  await page.locator('.tnode', { hasText: 'orders' }).click();
  await expect.poll(async () => (await sec('orders').boundingBox())!.y).toBeLessThan(200);
  // A link inside the documentation goes to the other table; "Torna al diagramma" goes back up.
  await sec('orders').getByRole('button', { name: 'public.users' }).first().click();
  await expect.poll(async () => { const b = (await sec('users').boundingBox())!; return b.y >= 0 && b.y < 600; }).toBe(true); // the last section cannot reach the top: the page ends
  await sec('users').getByRole('link', { name: /Torna al diagramma/ }).click();
  await expect.poll(async () => (await page.locator('.tnode').first().boundingBox())!.y).toBeGreaterThan(0);
  expect(errors).toEqual([]);
});

test('the page of a database without schemas shows names alone', async ({ page }) => {
  const inMain = <T extends Table>(t: T): T => ({ ...t, name: { ...t.name, schema: 'main' }, foreign_keys: t.foreign_keys.map((f) => ({ ...f, ref_table: { ...f.ref_table, schema: 'main' } })) });
  await load(page, { ...DOC, plain_names: true, tables: [inMain(users), inMain(orders)], views: { 'main.users': ['main.v_users'] }, diagrams: {} });
  await expect(page.getByRole('article', { name: 'Documentazione users' })).toContainText('v_users');
  await page.getByRole('button', { name: 'orders', exact: true }).first().click();
  await expect(page.getByRole('article', { name: 'Documentazione orders' })).toContainText('→ users');
  await expect(page.locator('#root')).not.toContainText(/\bmain\b/);
});
