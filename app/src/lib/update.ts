import type { UpdateInfo, UpdateProgress } from '../api/core';
import { decimal, tr, type Lang } from './lang';

const mb = (n: number) => decimal((n / 1_000_000).toFixed(1));

/** How far a download is: its text, and the share done when the size is known. */
export function progressText(p: UpdateProgress): { text: string; share?: number } {
  if (p.installing) return { text: tr('Installazione…', 'Installing…'), share: 1 };
  if (!p.total) return { text: tr('Scaricamento: {0} MB', 'Downloading: {0} MB', mb(p.done)) };
  return { text: tr('Scaricamento: {0} di {1} MB', 'Downloading: {0} of {1} MB', mb(p.done), mb(p.total)), share: Math.min(1, p.done / p.total) };
}

/** A piece of a line: plain, `code` or **bold**. */
export interface Piece { text: string; as?: 'code' | 'b' }
/** A paragraph, or the items of a list. */
export type NotesBlock = { text: Piece[] } | { items: Piece[][] };

const pieces = (line: string): Piece[] => line.split(/(`[^`]+`|\*\*[^*]+\*\*)/).filter(Boolean).map((t) =>
  /^`.+`$/.test(t) ? { text: t.slice(1, -1), as: 'code' } : /^\*\*.+\*\*$/.test(t) ? { text: t.slice(2, -2), as: 'b' } : { text: t });

/** What is new in a version, in this language or else in English. It reads what docs/release-notes*.md
 * use of Markdown: paragraphs, one list level, code and bold. */
export function releaseNotes({ notes }: UpdateInfo, lang: Lang): { lang: Lang; blocks: NotesBlock[] } | undefined {
  const l = notes[lang] ? lang : 'en';
  if (!notes[l]) return undefined;
  const blocks: NotesBlock[] = [];
  for (const part of notes[l].replace(/\r/g, '').split(/\n(?=- )|\n{2,}/)) {
    const line = part.replace(/\s+/g, ' ').trim();
    const last = blocks.at(-1);
    if (!line) continue;
    if (!line.startsWith('- ')) blocks.push({ text: pieces(line) });
    else if (last && 'items' in last) last.items.push(pieces(line.slice(2)));
    else blocks.push({ items: [pieces(line.slice(2))] });
  }
  return { lang: l, blocks };
}
