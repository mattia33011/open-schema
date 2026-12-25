import { describe, expect, it } from 'vitest';
import { LEVEL_LABEL, summarize } from './report';

describe('summarize', () => {
  it('puts lost items first, keeps order within a level and counts each level', () => {
    const r = summarize([
      { level: 'info', object: 'a', message: '1' },
      { level: 'lost', object: 'b', message: '2' },
      { level: 'warning', object: 'c', message: '3' },
      { level: 'lost', object: 'd', message: '4' },
    ]);
    expect(r.items.map((i) => i.object)).toEqual(['b', 'd', 'c', 'a']);
    expect(r.counts).toEqual({ lost: 2, warning: 1, info: 1 });
  });
  it('names every level', () => {
    expect(LEVEL_LABEL()).toEqual({ lost: 'Non convertito', warning: 'Approssimato', info: 'Informazione' });
  });
  it('handles an empty report', () => {
    expect(summarize([])).toEqual({ items: [], counts: { lost: 0, warning: 0, info: 0 } });
  });
});
