import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ReviewItem } from '../api/bindings';
import ts from 'typescript';
import { count, decimal, DICTIONARIES, knownLang, lang, LANG_CODES, setLang, tr } from './lang';
import { duration, seconds } from './datasource';
import { originLabel } from './review';

// Outside a component: the hook only subscribes and reads.
const react = vi.hoisted(() => ({ changed: vi.fn(), stop: () => {} }));
vi.mock('react', () => ({
  useSyncExternalStore: (subscribe: (f: () => void) => () => void, get: () => string) => { react.stop = subscribe(react.changed); return get(); },
}));

const SOURCES = import.meta.glob<string>('../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true });
/** The `{0}`, `{1}`… of a text. */
const places = (t: string) => [...new Set(t.match(/\{\d\}/g))].sort();
/** Spaces before and after a text: it is put together with others. */
const around = (t: string) => [t.length - t.trimStart().length, t.length - t.trimEnd().length];

afterEach(() => { vi.unstubAllGlobals(); setLang('it'); });

describe('language', () => {
  it('starts from the choice, else in English', () => {
    for (const l of LANG_CODES) expect(knownLang(l)).toBe(l);
    expect(knownLang(null)).toBe('en');
    expect(knownLang(undefined)).toBe('en');
    expect(knownLang('xx')).toBe('en');
  });
  it('fills the values in, in the order of each language', () => {
    expect(tr('{0} di {1}', '{1}: {0}', 1, 'a{0}')).toBe('1 di a{0}');
    setLang('de');
    expect(tr('Eliminare {0}?', 'Delete {0}?', 'orders')).toBe('orders löschen?');
    expect(tr('manca', 'not in the dictionary')).toBe('not in the dictionary');
    expect([decimal(1.5), count(1234567)]).toEqual(['1,5', '1.234.567']);
  });
  it('has every text of the app in every language, and no other', () => {
    const texts = new Set<string>();
    for (const [file, code] of Object.entries(SOURCES)) {
      if (file.endsWith('.test.ts')) continue;
      const source = ts.createSourceFile(file, code, ts.ScriptTarget.Latest, false, file.endsWith('x') ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
      const visit = (n: ts.Node) => {
        if (ts.isCallExpression(n) && ts.isIdentifier(n.expression) && n.expression.text === 'tr') {
          const [it, en, ...values] = n.arguments;
          if (!ts.isStringLiteral(it) || !ts.isStringLiteral(en)) throw new Error(`${file}: tr() needs two plain texts: values go in as {0}, {1}…`);
          expect([places(it.text), places(en.text).length], `${file}: ${en.text}`).toEqual([places(en.text), values.length]);
          texts.add(en.text);
        }
        ts.forEachChild(n, visit);
      };
      visit(source);
    }
    expect(texts.size).toBeGreaterThan(700);
    for (const [l, dictionary] of Object.entries(DICTIONARIES)) {
      expect([...texts].filter((t) => !dictionary[t]), `${l}: missing`).toEqual([]);
      expect(Object.keys(dictionary).filter((t) => !texts.has(t)), `${l}: no longer used`).toEqual([]);
      for (const t of texts) expect([places(dictionary[t]), around(dictionary[t])], `${l}: ${t}`).toEqual([places(t), around(t)]);
    }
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
