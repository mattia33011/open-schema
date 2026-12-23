import { describe, expect, it } from 'vitest';
import { csv } from './csv';

describe('csv', () => {
  it('quotes commas, quotes and line breaks; NULL is empty', () => {
    expect(csv(['a', 'b'], [['1', null], ['x,y', 'say "hi"'], ['l1\nl2', '']])).toBe('a,b\n1,\n"x,y","say ""hi"""\n"l1\nl2",');
  });
});
