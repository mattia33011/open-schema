import { expect, it } from 'vitest';
import { progressText } from './update';

it('says how far a download is', () => {
  expect(progressText({ done: 2_500_000, total: 10_000_000, installing: false })).toEqual({ text: 'Scaricamento: 2,5 di 10,0 MB', share: 0.25 });
  expect(progressText({ done: 2_500_000, total: null, installing: false })).toEqual({ text: 'Scaricamento: 2,5 MB' });
  expect(progressText({ done: 12, total: 10, installing: false }).share).toBe(1);
  expect(progressText({ done: 10, total: 10, installing: true })).toEqual({ text: 'Installazione…', share: 1 });
});
