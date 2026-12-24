import { expect, it } from 'vitest';
import { mergeReading, nextEnd } from './reading';

it('keeps each table until its time, never shortening it', () => {
  const a = mergeReading(new Map(), 1000, { 'public.a': 500, 'public.b': 2000, 'public.c': 0 });
  expect([...a]).toEqual([['public.a', 1500], ['public.b', 3000]]);
  expect(nextEnd(a, 1100)).toBe(400);
  expect([...mergeReading(a, 1200, { 'public.b': 100 })]).toEqual([['public.a', 1500], ['public.b', 3000]]);
  const later = mergeReading(a, 1500);
  expect([...later.keys()]).toEqual(['public.b']);
  expect(mergeReading(later, 1600)).toBe(later); // nothing changed: no redraw
  expect(nextEnd(mergeReading(later, 3000), 3000)).toBeUndefined();
  expect(nextEnd(later, 9000)).toBe(0);
});
