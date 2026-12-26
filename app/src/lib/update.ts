import type { UpdateProgress } from '../api/core';
import { decimal, tr } from './lang';

const mb = (n: number) => decimal((n / 1_000_000).toFixed(1));

/** How far a download is: its text, and the share done when the size is known. */
export function progressText(p: UpdateProgress): { text: string; share?: number } {
  if (p.installing) return { text: tr('Installazione…', 'Installing…'), share: 1 };
  if (!p.total) return { text: tr('Scaricamento: {0} MB', 'Downloading: {0} MB', mb(p.done)) };
  return { text: tr('Scaricamento: {0} di {1} MB', 'Downloading: {0} of {1} MB', mb(p.done), mb(p.total)), share: Math.min(1, p.done / p.total) };
}
