import { expect, it } from 'vitest';
import { POP_STYLES } from './appearance';

it('offers the opaque style first, then the glass ones, each once', () => {
  expect(POP_STYLES.map(([v]) => v)).toEqual(['plain', 'frosted', 'liquid', 'smoke']);
});
