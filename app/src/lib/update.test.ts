import { expect, it } from 'vitest';
import { LANG_CODES } from './lang';
import { progressText, releaseNotes } from './update';

const NOTES = import.meta.glob<string>('../../../docs/release-notes*.md', { query: '?raw', import: 'default', eager: true });

it('says how far a download is', () => {
  expect(progressText({ done: 2_500_000, total: 10_000_000, installing: false })).toEqual({ text: 'Scaricamento: 2,5 di 10,0 MB', share: 0.25 });
  expect(progressText({ done: 2_500_000, total: null, installing: false })).toEqual({ text: 'Scaricamento: 2,5 MB' });
  expect(progressText({ done: 12, total: 10, installing: false }).share).toBe(1);
  expect(progressText({ done: 10, total: 10, installing: true })).toEqual({ text: 'Installazione…', share: 1 });
});

it('reads the notes in the chosen language, else in English', () => {
  const notes = { en: 'New.\r\n\r\n- a `b` and **c**\n- two\n  lines\n\n\nEnd.\n', it: '- uno' };
  expect(releaseNotes({ version: '1', notes }, 'it')).toEqual({ lang: 'it', blocks: [{ items: [[{ text: 'uno' }]] }] });
  expect(releaseNotes({ version: '1', notes }, 'de')).toEqual({ lang: 'en', blocks: [
    { text: [{ text: 'New.' }] },
    { items: [[{ text: 'a ' }, { text: 'b', as: 'code' }, { text: ' and ' }, { text: 'c', as: 'b' }], [{ text: 'two lines' }]] },
    { text: [{ text: 'End.' }] },
  ] });
  expect(releaseNotes({ version: '1', notes: { en: ' ' } }, 'en')?.blocks).toEqual([]);
  expect(releaseNotes({ version: '1', notes: {} }, 'en')).toBeUndefined();
});

it('has the notes of the next release in every language, with the same items and code', () => {
  const shape = (l: string) => {
    const text = NOTES[`../../../docs/release-notes${l === 'en' ? '' : `.${l}`}.md`];
    expect(text, l).toBeTruthy();
    const { blocks } = releaseNotes({ version: '1', notes: { en: text } }, 'en')!;
    const code = (p: { text: string; as?: string }[]) => p.filter((x) => x.as === 'code').map((x) => x.text).sort();
    return blocks.map((b) => ('items' in b ? b.items.map(code) : code(b.text)));
  };
  for (const l of LANG_CODES) expect(shape(l), l).toEqual(shape('en'));
  expect(Object.keys(NOTES)).toHaveLength(LANG_CODES.length);
});
