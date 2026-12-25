import { describe, expect, it } from 'vitest';
import { MAX_RECENT, parseRecent, pushRecent } from './recent';

describe('recent projects', () => {
  it('puts the opened one first, without duplicates, capped', () => {
    expect(pushRecent(['/a', '/b'], '/b')).toEqual(['/b', '/a']);
    const many = Array.from({ length: 20 }, (_, i) => `/p${i}`);
    expect(pushRecent(many, '/new')).toHaveLength(MAX_RECENT);
    expect(pushRecent(many, '/new')[0]).toBe('/new');
  });
  it('reads the stored list, the old single entry, and survives garbage', () => {
    expect(parseRecent('["/a","/b"]')).toEqual(['/a', '/b']);
    expect(parseRecent(undefined, '/old')).toEqual(['/old']);
    expect(parseRecent('nope', '/old')).toEqual(['/old']);
    expect(parseRecent('nope')).toEqual([]);
    expect(parseRecent('{}')).toEqual([]);
    expect(parseRecent('[1,"/a"]')).toEqual(['/a']);
  });
});
