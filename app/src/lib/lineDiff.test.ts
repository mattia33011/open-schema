import { describe, expect, it } from 'vitest';
import { lineDiff } from './lineDiff';

const numbered = (n: number, change?: number) => Array.from({ length: n }, (_, i) => (i === change ? 'changed' : `l${i}`)).join('\n') + '\n';

describe('lineDiff', () => {
  it('marks added and removed lines with their numbers', () => {
    expect(lineDiff('a\nb\nc\n', 'a\nB\nc\n')).toEqual([
      { kind: 'ctx', text: 'a', a: 1, b: 1 }, { kind: 'del', text: 'b', a: 2 }, { kind: 'add', text: 'B', b: 2 }, { kind: 'ctx', text: 'c', a: 3, b: 3 },
    ]);
  });
  it('a missing side is all additions or all removals', () => {
    expect(lineDiff(null, 'x\ny').map((l) => l.kind)).toEqual(['add', 'add']);
    expect(lineDiff('x\ny\n', null).map((l) => l.kind)).toEqual(['del', 'del']);
  });
  it('folds long equal runs into a gap, keeping three lines of context', () => {
    const d = lineDiff(numbered(20), numbered(20, 10));
    expect(d.filter((l) => l.kind === 'gap').map((l) => l.text)).toEqual(['7', '6']);
    expect(d.filter((l) => l.kind === 'ctx')).toHaveLength(6);
  });
  it('identical texts show nothing but a gap', () => {
    expect(lineDiff('a\nb\n', 'a\nb\n').every((l) => l.kind !== 'add' && l.kind !== 'del')).toBe(true);
  });
});
