import { expect, test, type Page } from '@playwright/test';
import type { GitInfo, ProjectView, ReviewItem, Table } from '../src/api/bindings';

const t: Table = {
  name: { schema: 'public', name: 'customer' },
  columns: [{ name: 'id', data_type: 'bigint', not_null: true, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] }],
  constraints: [], foreign_keys: [], indexes: [], comment: 'Clienti', owner: null, annotations: [],
};
const VIEW: ProjectView = { root: '/tmp/progetto', name: 'progetto', tables: [t], objects: [], diagrams: {}, issues: [], review: [], can_undo: false, can_redo: false };
const info = (o: Partial<GitInfo> = {}): GitInfo => ({ installed: true, repo: true, user_name: 'a', user_email: 'a@x', configured: true, branch: 'main', upstream: 'origin/main', ahead: 0, behind: 0, remotes: ['origin'], changed: ['schema/public/customer.sql'], conflicts: [], merging: false, stash: false, ...o });
const item: ReviewItem = { target: { kind: 'Table', table: t.name }, change: 'Modified', mark: { from: 'mcp:claude-code', at: '2026-01-01T10:00:00Z' }, before: 'a', after: 'b' };

async function open(page: Page, extra: Record<string, unknown> = {}, view: ProjectView = VIEW) {
  await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view, calls: [], ...extra });
  await page.goto('/');
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.locator('.tnode')).toHaveCount(1);
}
const calls = (page: Page) => page.evaluate(() => (window as unknown as { __OPEN_SCHEMA_E2E__: { calls: { cmd: string; args: Record<string, unknown> }[] } }).__OPEN_SCHEMA_E2E__.calls);
const named = async (page: Page, cmd: string) => (await calls(page)).filter((c) => c.cmd === cmd);
const menu = async (page: Page, item: string) => { await page.getByRole('button', { name: /main/ }).click(); await page.getByRole('menuitem', { name: item }).click(); };

test('without Git installed the menu only says so, and nothing breaks', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Git', exact: true }).click();
  await expect(page.getByRole('menuitem', { name: 'Git non è installato' })).toBeDisabled();
});

test('a folder that is not a repository offers Inizializza Git, with an optional remote', async ({ page }) => {
  await open(page, { git: { info: info({ repo: false, configured: false, branch: null, upstream: null, remotes: [], changed: [] }) } });
  await page.getByRole('button', { name: 'Git', exact: true }).click();
  await page.getByRole('menuitem', { name: 'Inizializza Git…' }).click();
  await page.getByRole('button', { name: 'Inizializza' }).click();
  expect((await named(page, 'git_init'))[0].args).toEqual({ remote: null });
});

test('Commit e push: the message comes from the model diff, the trailer from the agents, and marks warn', async ({ page }) => {
  await open(page, { git: { info: info(), draft: { message: 'add table public.customer', assisted_by: ['claude-code'] } } }, { ...VIEW, review: [item] });
  await menu(page, 'Commit e push…');
  await expect(page.getByLabel('Messaggio del commit')).toHaveValue('add table public.customer');
  await expect(page.getByLabel('Trailer')).toHaveText('AI-Assisted: claude-code');
  await expect(page.getByRole('alert')).toContainText('1 modifiche da revisionare');
  await page.getByLabel('Messaggio del commit').fill('Edited message');
  await page.getByRole('button', { name: 'Commit e push' }).click();
  await expect(page.getByRole('status').filter({ hasText: 'Commit inviato' })).toBeVisible();
  expect((await named(page, 'git_commit'))[0].args).toEqual({ message: 'Edited message' });
  expect(await named(page, 'git_push')).toHaveLength(1);
});

test('a rejected push is a guided pull and a new attempt', async ({ page }) => {
  await open(page, { git: { info: info(), pushes: [{ kind: 'Rejected' }, { kind: 'Pushed' }], pulls: [{ kind: 'Merged' }] } });
  await menu(page, 'Commit e push…');
  await page.getByRole('button', { name: 'Commit e push' }).click();
  await page.getByRole('button', { name: 'Pull e riprova il push' }).click();
  await expect(page.getByText('Commit inviato')).toBeVisible();
  expect((await calls(page)).map((c) => c.cmd).filter((c) => /git_(commit|push|pull)/.test(c))).toEqual(['git_commit', 'git_push', 'git_pull', 'git_push']);
});

test('the banner offers Pull when the remote has news', async ({ page }) => {
  await open(page, { git: { info: info({ behind: 2, changed: [] }), pulls: [{ kind: 'Merged' }] } });
  await expect(page.getByLabel('Git', { exact: true }).filter({ hasText: '2 commit nuovi' })).toBeVisible();
  await page.getByRole('button', { name: 'Pull', exact: true }).click();
  await expect(page.getByText('Pull completato')).toBeVisible();
});

test('a pull never overwrites silently: with local changes it asks for a commit or a stash', async ({ page }) => {
  await open(page, { git: { info: info({ behind: 1 }), pulls: [{ kind: 'Dirty' }, { kind: 'Merged' }] } });
  await page.getByRole('button', { name: 'Pull', exact: true }).click();
  await expect(page.getByRole('heading', { name: /modifiche non committate/ })).toBeVisible();
  await expect(page.getByText('schema/public/customer.sql')).toBeVisible();
  await page.getByRole('button', { name: 'Metti da parte e riapplica' }).click();
  expect((await named(page, 'git_pull')).map((c) => c.args.stash)).toEqual([false, true]);
  await expect(page.getByText('Pull completato')).toBeVisible();
});

test('conflicts are resolved per file, then the merge is concluded; or cancelled after a confirmation', async ({ page }) => {
  const conflicted = info({ behind: 1, changed: [], merging: true, conflicts: [{ path: 'schema/public/a.sql', code: 'UU' }, { path: 'schema/public/b.sql', code: 'UD' }] });
  await open(page, { git: { info: conflicted, pulls: [] } });
  await page.getByRole('button', { name: 'Risolvi…' }).click();
  await expect(page.getByRole('button', { name: 'Concludi unione' })).toBeDisabled();
  await page.getByRole('button', { name: 'Mia schema/public/a.sql' }).click();
  await page.getByRole('button', { name: 'Loro schema/public/b.sql' }).click();
  await expect(page.getByText('Nessun file in conflitto.')).toBeVisible();
  const r = (await named(page, 'git_resolve')).map((c) => c.args);
  expect(r).toEqual([{ path: 'schema/public/a.sql', side: 'Mine' }, { path: 'schema/public/b.sql', side: 'Theirs' }]);
  await page.getByRole('button', { name: 'Concludi unione' }).click();
  await expect(page.getByText('Unione conclusa')).toBeVisible();
  expect(await named(page, 'git_finish_merge')).toHaveLength(1);
});

test('cancelling a merge asks first and uses the external tool on request', async ({ page }) => {
  await open(page, { git: { info: info({ changed: [], merging: true, conflicts: [{ path: 'schema/public/a.sql', code: 'UU' }] }) } });
  await page.getByRole('button', { name: 'Risolvi…' }).click();
  await page.getByRole('button', { name: 'Strumento schema/public/a.sql' }).click();
  expect((await named(page, 'git_resolve_tool'))[0].args).toEqual({ path: 'schema/public/a.sql' });
  await page.getByRole('button', { name: 'Annulla unione…' }).click();
  await expect(page.getByRole('heading', { name: /Annullare l'unione/ })).toBeVisible();
  expect(await named(page, 'git_abort_merge')).toHaveLength(0);
  await page.getByRole('button', { name: 'Annulla unione', exact: true }).click();
  expect(await named(page, 'git_abort_merge')).toHaveLength(1);
});

test('Confronta con…: pick a commit and see the model differences, read-only', async ({ page }) => {
  await open(page, { git: { info: info(), refs: [{ name: 'main', kind: 'branch', detail: 'x' }, { name: 'abc1234', kind: 'commit', detail: 'Add customers' }], diff: [{ ...item, mark: null, before: 'CREATE TABLE t (\n  id int,\n  a text\n);\n', after: 'CREATE TABLE t (\n  id bigint,\n  a text\n);\n' }] } });
  await menu(page, 'Confronta con…');
  await page.getByLabel('Commit o ramo').selectOption('abc1234');
  await expect(page.getByLabel('Differenze con abc1234')).toContainText('public.customer');
  await expect(page.getByRole('button', { name: /Accetta|Rifiuta/ })).toHaveCount(0);
  // The detail is a line diff: the changed line removed and added, the rest as context.
  await page.getByRole('button', { name: /Differenze di/ }).click();
  const diff = page.getByRole('group', { name: 'Differenze' });
  await expect(diff.locator('.ld.del')).toHaveText(/2\s*−\s*id int/);
  await expect(diff.locator('.ld.add')).toHaveText(/2\s*\+\s*id bigint/);
  await expect(diff.locator('.ld.ctx')).toHaveCount(3);
  expect((await named(page, 'git_diff'))[0].args).toEqual({ rev: 'abc1234' });
});

test('Esporta HTML in the documentation view', async ({ page }) => {
  await open(page);
  await page.getByRole('tab', { name: 'Documentazione' }).click();
  await page.getByRole('button', { name: 'Esporta HTML' }).click();
  await expect(page.getByText('Documentazione esportata in /tmp/documentazione.html')).toBeVisible();
});

test('Clona da Git…: URL, then the folder, then the cloned Project opens', async ({ page }) => {
  await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view: VIEW, calls: [], pick: '/tmp/clone' });
  await page.goto('/');
  await page.getByRole('button', { name: 'Clona da Git…' }).click();
  await page.getByRole('textbox').fill('https://example.com/r.git');
  await page.getByRole('button', { name: 'Scegli la cartella…' }).click();
  await expect(page.locator('.tnode')).toHaveCount(1);
  expect((await named(page, 'git_clone'))[0].args).toEqual({ url: 'https://example.com/r.git', into: '/tmp/clone' });
});

test('Clona da Git…: "Controlla" says what the repository holds before cloning', async ({ page }) => {
  const check = async (extra: Record<string, unknown>) => {
    await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view: VIEW, calls: [], ...extra });
    await page.goto('/');
    await page.getByRole('button', { name: 'Clona da Git…' }).click();
    await expect(page.getByRole('button', { name: 'Controlla il repository' })).toBeDisabled(); // no URL yet
    await page.getByRole('textbox').fill('https://example.com/r.git');
    await page.getByRole('button', { name: 'Controlla il repository' }).click();
  };
  await check({});
  await expect(page.getByRole('status')).toHaveText('Contiene open-schema.yaml: si apre come Progetto.');
  expect((await named(page, 'git_probe'))[0].args).toEqual({ url: 'https://example.com/r.git' });
  await page.getByRole('textbox').fill('https://example.com/other.git'); // a new URL forgets the old verdict
  await expect(page.getByRole('status')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Scegli la cartella…' })).toBeEnabled();
});

test('Clona da Git…: a repository without a Project is a warning, a failing check an error', async ({ page }) => {
  await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view: VIEW, calls: [], probe: { project: false, projects: [], dbs: 0 } });
  await page.goto('/');
  await page.getByRole('button', { name: 'Clona da Git…' }).click();
  await page.getByRole('textbox').fill('https://example.com/r.git');
  await page.getByRole('button', { name: 'Controlla il repository' }).click();
  await expect(page.getByRole('status')).toContainText('Non contiene open-schema.yaml né modelli .dbs');
  await expect(page.getByRole('button', { name: 'Scegli la cartella…' })).toBeEnabled(); // a warning, not a block
});

test('Clona da Git…: the check can fail with the Git message', async ({ page }) => {
  await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view: VIEW, calls: [], probeError: 'git clone: repository not found' });
  await page.goto('/');
  await page.getByRole('button', { name: 'Clona da Git…' }).click();
  await page.getByRole('textbox').fill('https://example.com/r.git');
  await page.getByRole('button', { name: 'Controlla il repository' }).click();
  await expect(page.getByRole('alert')).toContainText('repository not found');
});

async function clone(page: Page, extra: Record<string, unknown>) {
  await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view: VIEW, calls: [], pick: '/tmp/clone', ...extra });
  await page.goto('/');
  await page.getByRole('button', { name: 'Clona da Git…' }).click();
  await page.getByRole('textbox').fill('https://example.com/r.git');
  await page.getByRole('button', { name: 'Scegli la cartella…' }).click();
}

test('Clone: a Project in a subfolder is opened and the others are mentioned', async ({ page }) => {
  await clone(page, { cloneScan: { project: '/tmp/clone/db/shop', dbs: [], projects: ['/tmp/clone/db/shop', '/tmp/clone/other'] } });
  await expect(page.locator('.tnode')).toHaveCount(1);
  expect((await named(page, 'project_open'))[0].args).toEqual({ path: '/tmp/clone/db/shop' });
  await expect(page.getByText('Il repository contiene 2 Progetti: aperto shop')).toBeVisible();
});

test('Clone without a Project: the .dbs files found are offered, and only the chosen ones are imported', async ({ page }) => {
  const report = { report: [], issues: [] };
  await clone(page, { imported: report, cloneScan: { project: null, dbs: ['/tmp/clone/a/shop.dbs', '/tmp/clone/b/hr.dbs', '/tmp/clone/c/old.dbs'], projects: [] } });
  const d = page.getByRole('dialog', { name: 'Importa modelli DbSchema' });
  await expect(d.getByLabel('Importa a/shop.dbs')).toBeChecked();
  await d.getByLabel('Importa c/old.dbs').uncheck();
  await expect(d.getByRole('button', { name: 'Importa 2 modelli' })).toBeVisible();
  await d.getByRole('button', { name: 'Importa 2 modelli' }).click();
  expect((await named(page, 'import_dbs')).map((c) => c.args)).toEqual([
    { file: '/tmp/clone/a/shop.dbs', path: '/tmp/clone/open-schema/shop' },
    { file: '/tmp/clone/b/hr.dbs', path: '/tmp/clone/open-schema/hr' },
  ]);
  expect((await named(page, 'project_open'))[0].args).toEqual({ path: '/tmp/clone/open-schema/shop' });
  await expect(page.getByRole('dialog', { name: 'Import completato' })).toBeVisible();
});

test('Clone without a Project and without .dbs says so; "Non importare" leaves everything alone', async ({ page }) => {
  await clone(page, { cloneScan: { project: null, dbs: [], projects: [] } });
  await expect(page.getByRole('alert')).toContainText('né un Progetto open-schema né file .dbs');
  await page.reload();
  await clone(page, { cloneScan: { project: null, dbs: ['/tmp/clone/m.dbs'], projects: [] } });
  await page.getByRole('dialog', { name: 'Importa modelli DbSchema' }).getByRole('button', { name: 'Non importare' }).click();
  expect((await named(page, 'import_dbs'))).toHaveLength(0);
});
