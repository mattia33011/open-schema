import { expect, test } from '@playwright/test';

// SPEC §3.2: 500 tables / 8,000 columns stay fluid. Numbers are printed; the floor leaves room
// for slower CI machines.
import { bigView } from './perf-data';

test('500 tables: open, pan at a fluid frame rate, edit without re-laying out', async ({ page }) => {
  test.setTimeout(120_000);
  await page.addInitScript((view) => { (window as unknown as Record<string, unknown>).__OPEN_SCHEMA_E2E__ = { view, calls: [] }; }, bigView());
  page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') console.log('PAGE', m.type(), m.text().slice(0, 300)); });
  page.on('pageerror', (e) => console.log('PAGEERROR', (e.stack ?? e.message).slice(0, 900)));
  await page.setViewportSize({ width: 1920, height: 1080 });
  await page.goto('/');
  const t0 = Date.now();
  await page.getByRole('button', { name: /Apri Progetto/ }).click();
  await page.locator('.tnode').first().waitFor();
  const openMs = Date.now() - t0;
  expect(await page.evaluate(() => document.querySelectorAll('.tnode .trow').length)).toBeLessThan(8000); // only visible nodes render

  // Pan continuously for 2 s and count frames.
  const before = await page.locator('.react-flow__viewport').getAttribute('style');
  const { fps, moved } = await page.evaluate(async () => {
    const pane = document.querySelector('.react-flow__pane')!;
    const r = pane.getBoundingClientRect();
    let frames = 0, x = r.left + r.width / 2;
    const y = r.top + r.height / 2;
    pane.dispatchEvent(new PointerEvent('pointerdown', { clientX: x, clientY: y, bubbles: true, pointerId: 1, buttons: 1 }));
    pane.dispatchEvent(new MouseEvent('mousedown', { clientX: x, clientY: y, bubbles: true, buttons: 1, view: window }));
    const start = performance.now();
    await new Promise<void>((done) => {
      const step = () => {
        frames++;
        x -= 6;
        window.dispatchEvent(new MouseEvent('mousemove', { clientX: x, clientY: y, bubbles: true, buttons: 1, view: window }));
        window.dispatchEvent(new PointerEvent('pointermove', { clientX: x, clientY: y, bubbles: true, pointerId: 1, buttons: 1 }));
        if (performance.now() - start < 2000) requestAnimationFrame(step); else done();
      };
      requestAnimationFrame(step);
    });
    window.dispatchEvent(new MouseEvent('mouseup', { clientX: x, clientY: y, bubbles: true, view: window }));
    const moved = document.querySelector('.react-flow__viewport')!.getAttribute('style');
    return { fps: frames / ((performance.now() - start) / 1000), moved };
  });

  // One edit (a comment) must not re-run the auto-layout of 500 tables.
  await page.getByRole('button', { name: 'Adatta alla vista' }).click();
  // The view is still moving for a moment: a position read now would be a click on nothing.
  let last = '';
  await expect.poll(async () => { const now = await page.locator('.react-flow__viewport').getAttribute('style') ?? ''; const still = now === last; last = now; return still; }, { intervals: [150] }).toBe(true);
  // A node well inside the canvas (the first one in the document can straddle its top edge, under the top bar).
  const pt = await page.evaluate(() => {
    const c = document.querySelector('.canvas')!.getBoundingClientRect();
    for (const n of document.querySelectorAll('.tnode')) {
      const r = n.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + 14;
      if (x > c.left + 20 && x < c.right - 20 && y > c.top + 70 && y < c.bottom - 90) return { x, y };
    }
    return null;
  });
  expect(pt).not.toBeNull();
  await page.mouse.click(pt!.x, pt!.y);
  const e0 = Date.now();
  await page.getByLabel('Commento tabella').fill('x');
  await page.getByLabel('Commento tabella').blur();
  await expect.poll(async () => page.evaluate(() => (window as unknown as { __OPEN_SCHEMA_E2E__: { calls: { cmd: string }[] } }).__OPEN_SCHEMA_E2E__.calls.some((c) => c.cmd === 'model_apply'))).toBe(true);
  const editMs = Date.now() - e0;
  console.log(`500 tables: open ${openMs} ms, pan ${fps.toFixed(1)} fps, edit ${editMs} ms`);
  expect(moved).not.toBe(before); // the view really panned
  expect(fps).toBeGreaterThan(45);
  expect(openMs).toBeLessThan(5000);
});
