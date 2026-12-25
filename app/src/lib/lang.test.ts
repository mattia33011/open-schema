import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ReviewItem } from '../api/bindings';
import { decimal, initialLang, lang, setLang, tr } from './lang';
import { duration, seconds } from './datasource';
import { originLabel } from './review';

// Outside a component: the hook only subscribes and reads.
const react = vi.hoisted(() => ({ changed: vi.fn(), stop: () => {} }));
vi.mock('react', () => ({
  useSyncExternalStore: (subscribe: (f: () => void) => () => void, get: () => string) => { react.stop = subscribe(react.changed); return get(); },
}));

afterEach(() => { vi.unstubAllGlobals(); setLang('it'); });

describe('language', () => {
  it('starts from the choice, then from the system', () => {
    expect(initialLang('en', 'it-IT')).toBe('en');
    expect(initialLang('it', 'en-US')).toBe('it');
    expect(initialLang(null, 'it')).toBe('it');
    expect(initialLang('xx', 'IT-it')).toBe('it');
    expect(initialLang(null, 'fr-FR')).toBe('en');
    expect(initialLang(undefined, undefined)).toBe('en');
  });
  it('switches texts and numbers', () => {
    expect([lang(), tr('a', 'b'), decimal(1.5), seconds(600)]).toEqual(['it', 'a', '1,5', '0,6 s']);
    setLang('en');
    expect([lang(), tr('a', 'b'), decimal('1.5'), duration(1250)]).toEqual(['en', 'b', '1.5', '1.25 s']);
    expect(originLabel({ mark: { from: 'esterna' } } as ReviewItem)).toBe('external');
  });
  it('tells the components that use it, until they are gone', async () => {
    vi.resetModules(); // the setup file loaded it with the real React
    const { setLang, useLang } = await import('./lang');
    setLang('it');
    expect(useLang()).toBe('it');
    setLang('en');
    expect(react.changed).toHaveBeenCalledTimes(1);
    react.stop();
    setLang('it');
    expect(react.changed).toHaveBeenCalledTimes(1);
  });
  it('is remembered and set on the page', () => {
    const setItem = vi.fn();
    const documentElement = { lang: '' };
    vi.stubGlobal('localStorage', { setItem });
    vi.stubGlobal('document', { documentElement });
    setLang('en');
    expect(setItem).toHaveBeenCalledWith('lang', 'en');
    expect(documentElement.lang).toBe('en');
  });
});
