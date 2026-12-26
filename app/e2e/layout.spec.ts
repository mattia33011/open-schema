// Layout at the sizes the desktop window can have (minimum 1100 x 700): nothing is covered, cut off
// or squeezed. Positions and real hit tests, not only "the element exists": Playwright scrolls hidden
// containers by itself, a user cannot.
import { expect, test, type Page } from '@playwright/test';
import { viaMore } from './menus';
import type { ProjectView, Table } from '../src/api/bindings';

const col = (name: string, data_type: string, not_null = false) => ({ name, data_type, not_null, default: null, identity: null, generated: null, collation: null, comment: null, annotations: [] });
const customer: Table = { name: { schema: 'public', name: 'customer' }, columns: [col('id', 'bigint', true), col('email', 'text', true), col('name', 'text')], constraints: [{ name: 'customer_pkey', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }], foreign_keys: [], indexes: [], comment: 'Clienti', owner: null, annotations: [] };
const orders: Table = { name: { schema: 'store', name: 'orders' }, columns: [col('id', 'bigint', true), col('customer_id', 'bigint')], constraints: [{ name: 'orders_pkey', kind: { PrimaryKey: { columns: ['id'] } }, annotations: [] }], foreign_keys: [], indexes: [], comment: null, owner: null, annotations: [] };
const review = [{ target: { kind: 'Column', table: customer.name, name: 'coupon' }, change: 'Added', mark: { from: 'mcp:claude-code', at: '2026-11-14T10:05:00Z' }, before: null, after: 'coupon text' }];
const VIEW = { root: '/tmp/progetto', name: 'progetto', tables: [customer, orders], objects: [], diagrams: {}, issues: [], review: [], can_undo: true, can_redo: false } as unknown as ProjectView;
const shop = (id: string) => ({ id, name: `Shop ${id}`, dialect: 'postgres', host: 'localhost', port: 5432, database: 'shop_dev', user: 'dev', ssl: 'prefer' });
const DS = (env = 'dev', ds = 'Shop shop-dev') => ({ datasources: [{ ...shop('shop-dev'), name: ds }, shop('shop-ro')], environments: [{ name: env, color: '#4FC48D', protected: false, datasource: 'shop-dev' }, { name: 'prod', color: null, protected: true, datasource: 'shop-ro' }], protected: {}, baselines: {}, path: '/home/u/.config/open-schema/datasources.yaml' });
const AGENTS = { agents: [{ id: 'claude', name: 'Claude Code', bin: 'claude', launch: 'claude', file: '.mcp.json', steps: '', prompt_arg: '', found: true, linked: true }], command: null };

async function boot(page: Page, size: [number, number], extra: Record<string, unknown> = {}) {
  await page.setViewportSize({ width: size[0], height: size[1] });
  await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view: VIEW, calls: [], agents: AGENTS, ds: DS(), windowControls: true, ...extra });
  await page.goto('/');
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await expect(page.locator('.tnode')).toHaveCount(2);
}

/** The element is fully inside the window and what is on top at its centre is the element itself. */
async function reachable(page: Page, selector: string) {
  return page.evaluate((sel) => {
    const el = document.querySelector(sel);
    if (!el) return `${sel}: missing`;
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) return `${sel}: empty`;
    if (r.left < -0.5 || r.top < -0.5 || r.right > innerWidth + 0.5 || r.bottom > innerHeight + 0.5) return `${sel}: outside the window (${Math.round(r.left)},${Math.round(r.top)} → ${Math.round(r.right)},${Math.round(r.bottom)})`;
    const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return top && el.contains(top) ? null : `${sel}: covered by ${top?.className || top?.tagName}`;
  }, selector);
}

const SIZES: [number, number][] = [[2300, 1000], [1920, 1000], [1700, 900], [1500, 900], [1300, 800], [1200, 720], [1100, 700]];

for (const size of SIZES) {
  test(`top bar at ${size.join('x')}: window controls inside, nothing squeezed or scrolled`, async ({ page }) => {
    await boot(page, size);
    expect(await reachable(page, '.win-btn.close')).toBeNull();
    expect(await reachable(page, '.win-controls .win-btn[aria-label="Riduci a icona"]')).toBeNull();
    const bar = await page.evaluate(() => {
      const tb = document.querySelector('header.topbar') as HTMLElement;
      const tabs = tb.querySelector('[role=tablist]')!.getBoundingClientRect();
      return { overflow: tb.scrollWidth - tb.clientWidth, tabs: Math.round(tabs.width), page: document.documentElement.scrollWidth - innerWidth };
    });
    expect(bar.overflow).toBeLessThanOrEqual(0);
    expect(bar.page).toBeLessThanOrEqual(0);
    expect(bar.tabs).toBeGreaterThanOrEqual(190); // "Diagramma | Documentazione" was squeezed to a few pixels
    for (const n of [1, 2]) expect(await reachable(page, `header [role=tablist] button:nth-of-type(${n})`)).toBeNull();
    expect(await reachable(page, 'button[aria-label="Agente"]')).toBeNull();
    expect(await reachable(page, 'button[aria-label="Ambiente"]')).toBeNull();
  });
}

for (const size of [[1300, 800], [1100, 700]] as [number, number][]) {
  test(`top bar at ${size.join('x')} with long Project and environment names`, async ({ page }) => {
    await boot(page, size, { view: { ...VIEW, name: 'un-progetto-con-un-nome-davvero-molto-lungo' }, ds: DS('produzione-europa-occidentale', 'Database di produzione per i clienti europei') });
    expect(await reachable(page, '.win-btn.close')).toBeNull();
    const overflow = await page.evaluate(() => { const tb = document.querySelector('header.topbar') as HTMLElement; return tb.scrollWidth - tb.clientWidth; });
    expect(overflow).toBeLessThanOrEqual(0);
    expect(await reachable(page, 'button[aria-label="Ambiente"]')).toBeNull();
  });
}

test('the top bar keeps few controls: the rest is in "Altre azioni" and in the Sincronizza menu', async ({ page }) => {
  await boot(page, [1300, 800]);
  for (const gone of ['Importa', 'DDL completo', 'Collega coding agent', 'Confronta', 'Aspetto']) await expect(page.locator('.topbar').getByRole('button', { name: gone, exact: true })).toHaveCount(0);
  await page.locator('.topbar').getByRole('button', { name: 'Altre azioni' }).click();
  await expect(page.getByRole('menu', { name: 'Altre azioni' }).getByRole('menuitem, menuitemradio')).toBeDefined();
  for (const item of ['Esporta', 'Importa DDL…', 'Datasource…', 'Collega coding agent', 'Tema chiaro']) await expect(page.getByRole('menu', { name: 'Altre azioni' }).getByText(item)).toBeVisible();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Opzioni di sincronizzazione' }).click();
  await expect(page.getByRole('menu', { name: 'Opzioni di sincronizzazione' }).getByRole('menuitem')).toHaveText(['Confronta con il database', 'DDL completo']);
});

test('panels at the smallest window: every panel inside it, the diagram keeps room, buttons clickable', async ({ page }) => {
  await boot(page, [1100, 700], { view: { ...VIEW, review } });
  await page.locator('.tnode').first().click();
  // The changes to review open the agent's panel on the right; a terminal started there joins them.
  await page.getByRole('button', { name: 'Agenti e terminali' }).click();
  await page.getByRole('menuitem', { name: 'Nuovo terminale' }).click();
  await expect(page.getByRole('region', { name: 'Modifiche da rivedere' })).toBeVisible();
  for (const sel of ['.sidebar', '.inspector', '.rev', '.rev-bar', '.term-panel', '.canvas', '.statusbar']) expect(await reachable(page, sel), sel).toBeNull();
  const canvas = await page.locator('.canvas').boundingBox();
  expect(canvas!.width).toBeGreaterThanOrEqual(200);
  for (const name of ['Rifiuta tutte', 'Accetta tutte']) {
    const b = page.getByRole('button', { name, exact: true });
    const box = (await b.boundingBox())!;
    expect(box.x + box.width).toBeLessThanOrEqual(1100); // the header wraps instead of cutting its buttons
    await expect(b).toBeVisible();
  }
});

for (const size of [[1440, 900], [1100, 700], [960, 600]] as [number, number][]) {
  test(`Datasource dialog at ${size.join('x')}: inside the window, its action buttons always reachable`, async ({ page }) => {
    await boot(page, size);
    await viaMore(page, 'Datasource…');
    await page.getByRole('button', { name: 'Aggiungi' }).click();
    expect(await reachable(page, '.dialog')).toBeNull();
    // A long form scrolls inside the dialog; the footer, with Salva, never leaves the screen.
    const form = await page.evaluate(() => { const f = document.querySelector('.ds-form') as HTMLElement; return { scrolls: f.scrollHeight > f.clientHeight, fits: f.getBoundingClientRect().bottom <= document.querySelector('.dialog-f')!.getBoundingClientRect().top + 1 }; });
    expect(form.fits).toBe(true);
    for (const name of ['Salva', 'Test connessione', 'Chiudi']) {
      const idx = await page.evaluate((n) => [...document.querySelectorAll('.dialog-f button')].findIndex((b) => (b as HTMLElement).innerText.trim() === n), name);
      expect(idx, name).toBeGreaterThanOrEqual(0);
      expect(await page.evaluate(([i]) => {
        const b = document.querySelectorAll('.dialog-f button')[i as number];
        const r = b.getBoundingClientRect();
        const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        return r.bottom <= innerHeight && r.right <= innerWidth && !!top && b.contains(top);
      }, [idx]), `${name} reachable`).toBe(true);
    }
    if (size[1] <= 700) expect(form.scrolls).toBe(true); // long form, short window: it scrolls instead of being cut
  });
}

test('status bar at the smallest window: one line, the long Project path is shortened, not wrapped', async ({ page }) => {
  await boot(page, [1100, 700], { view: { ...VIEW, root: '/home/utente/' + 'una/cartella/molto/lunga/di/progetti/con/un/percorso/davvero/esagerato/'.repeat(4) + 'shipments' } });
  const bar = await page.locator('.statusbar').evaluate((e) => { const r = e.getBoundingClientRect(); return { h: Math.round(r.height), bottom: Math.round(r.bottom), overflow: e.scrollWidth - e.clientWidth }; });
  expect(bar.h).toBe(28);
  expect(bar.bottom).toBeLessThanOrEqual(700);
  expect(bar.overflow).toBeLessThanOrEqual(0);
  const path = await page.locator('.sb-path').evaluate((e) => ({ cut: e.scrollWidth > e.clientWidth, h: e.getBoundingClientRect().height }));
  expect(path.cut).toBe(true);
  expect(path.h).toBeLessThan(20);
});

// Issue #1: the legend ran out of the "Show in the tables" menu, over its border.
for (const [locale, view, more, add] of [['it-IT', 'Vista', 'Altre azioni', 'Aggiungi'], ['en-US', 'View', 'More actions', 'Add']]) {
  test.describe(`menus in ${locale}`, () => {
    test.use({ locale });
    test('every entry holds its text and stays inside its menu', async ({ page }) => {
      await page.setViewportSize({ width: 1100, height: 700 });
      await page.addInitScript((s) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = s; }, { view: VIEW, calls: [], agents: AGENTS, ds: DS(), windowControls: true });
      await page.goto('/');
      await page.getByRole('button', { name: locale === 'it-IT' ? /Apri Progetto/ : /Open Project/ }).click();
      await expect(page.locator('.tnode')).toHaveCount(2);
      let seen = 0;
      for (const name of [view, more, add]) {
        const button = page.locator(`button[aria-haspopup=menu][aria-label="${name}"]`);
        if (!(await button.count())) continue;
        await button.first().click();
        await expect(page.locator('.menu')).toBeVisible();
        expect(await page.evaluate(() => [...document.querySelectorAll('.menu')].flatMap((menu) => {
          const m = menu.getBoundingClientRect();
          return [...menu.querySelectorAll('.menu-item, .menu-item > span, .menu-heading')].filter((e) => {
            const r = e.getBoundingClientRect(), row = (e.closest('.menu-item') ?? e).getBoundingClientRect();
            return r.bottom > m.bottom || r.right > m.right || r.top < row.top - 1 || r.bottom > row.bottom + 1;
          }).map((e) => e.textContent);
        })), name).toEqual([]);
        if (name === view) await page.locator('.menu').screenshot({ path: `test-results/legend-${locale}.png` });
        seen++;
        await page.keyboard.press('Escape');
        await expect(page.locator('.menu')).toHaveCount(0);
      }
      expect(seen).toBeGreaterThanOrEqual(2);
    });
  });
}
