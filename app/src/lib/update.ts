import type { UpdateProgress } from '../api/core';
import { decimal, tr } from './lang';

const mb = (n: number) => decimal((n / 1_000_000).toFixed(1));

/** How far a download is: its text, and the share done when the size is known. */
export function progressText(p: UpdateProgress): { text: string; share?: number } {
  if (p.installing) return { text: tr('Installazione…', 'Installing…'), share: 1 };
  if (!p.total) return { text: tr(`Scaricamento: ${mb(p.done)} MB`, `Downloading: ${mb(p.done)} MB`) };
  return { text: tr(`Scaricamento: ${mb(p.done)} di ${mb(p.total)} MB`, `Downloading: ${mb(p.done)} of ${mb(p.total)} MB`), share: Math.min(1, p.done / p.total) };
}
