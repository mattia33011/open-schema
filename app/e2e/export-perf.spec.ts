import { expect, test } from '@playwright/test';
import { execSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import type { ExportDoc } from '../src/api/bindings';
import { bigView } from './perf-data';

// SPEC §12: the exported page (500 tables / 8,000 columns) shows its first diagram in under 2 s.
// The injection is the Rust one's: `<` and friends as \u escapes inside <script type="application/json">.
test('exported documentation: first diagram under 2 s with 500 tables', async ({ page }) => {
  test.setTimeout(180_000);
  if (!existsSync('dist-export/export.html')) execSync('npm run build:export', { stdio: 'inherit' });
  const { tables } = bigView();
  const doc: ExportDoc = {
    name: 'big', lang: 'it', tables, views: {},
    diagrams: { 'diagrams/main.yaml': { diagram: 'Tutte', show: 'columns', areas: [], notes: [], entities: tables.map((t, i) => ({ ref: `public.${t.name.name}`, x: (i % 25) * 300, y: Math.floor(i / 25) * 400, color: null, columns: null, ai: null })) } },
  };
  const json = JSON.stringify(doc).replace(/[<>&\u2028\u2029]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, '0')}`);
  const slot = '<script id="os-data" type="application/json"></script>';
  const html = readFileSync('dist-export/export.html', 'utf8');
  expect(html.split(slot)).toHaveLength(2);
  const out = 'test-results/export-perf/export.html';
  mkdirSync('test-results/export-perf', { recursive: true });
  writeFileSync(out, html.replace(slot, () => slot.replace('></script>', `>${json}</script>`)));
  const errors: string[] = [];
  page.on('pageerror', (e) => errors.push(e.message));
  await page.setViewportSize({ width: 1440, height: 900 });
  const t0 = Date.now();
  await page.goto(`file://${process.cwd()}/${out}#/diagram/${encodeURIComponent('diagrams/main.yaml')}`);
  await page.locator('.tnode').first().waitFor();
  const ms = Date.now() - t0;
  console.log(`first diagram: ${ms} ms`);
  expect(errors).toEqual([]);
  // GitHub's machines are shared and draw without a graphics card: there the test only catches a big step back.
  expect(ms).toBeLessThan(process.env.CI ? 4000 : 2000);
});
