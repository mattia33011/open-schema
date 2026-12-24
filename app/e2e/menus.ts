import { expect, type Page } from '@playwright/test';

/** The top bar's "Altre azioni" menu (the table inspector has its own button of that name). */
export async function viaMore(page: Page, item: string, role: 'menuitem' | 'menuitemradio' = 'menuitem') {
  await page.locator('.topbar').getByRole('button', { name: 'Altre azioni' }).click();
  await page.getByRole(role, { name: item }).click();
}

/** "Esporta" inside "Altre azioni". */
export async function viaExport(page: Page, item: string) {
  await viaMore(page, 'Esporta');
  await page.getByRole('menuitem', { name: item }).click();
}

/** The caret of "Sincronizza": Confronta, DDL completo. */
export async function viaSync(page: Page, item: string) {
  await page.getByRole('button', { name: 'Opzioni di sincronizzazione' }).click();
  await page.getByRole('menuitem', { name: item }).click();
}

/** "Nuovo diagramma" of the Diagrammi section: its "+" opens a small menu. */
export async function newDiagramMenu(page: Page, item: 'Nuovo diagramma' | 'Nuova cartella…' = 'Nuovo diagramma') {
  await page.getByRole('navigation', { name: 'Diagrammi' }).getByRole('button', { name: 'Nuovo diagramma', exact: true }).click();
  await page.getByRole('menuitem', { name: item }).click();
  await expect(page.getByRole('dialog')).toBeVisible();
}
