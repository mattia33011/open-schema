import type { UpdateProgress } from '../api/core';

const mb = (n: number) => (n / 1_000_000).toFixed(1).replace('.', ',');

/** How far a download is: its text, and the share done when the size is known. */
export function progressText(p: UpdateProgress): { text: string; share?: number } {
  if (p.installing) return { text: 'Installazione…', share: 1 };
  if (!p.total) return { text: `Scaricamento: ${mb(p.done)} MB` };
  return { text: `Scaricamento: ${mb(p.done)} di ${mb(p.total)} MB`, share: Math.min(1, p.done / p.total) };
}
