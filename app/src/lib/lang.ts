// The language of the interface. English unless the user chose another one. Italian and English are
// written side by side where the text is used; the others are in i18n/*.json, keyed by the English text.
import { useSyncExternalStore } from 'react';
import de from './i18n/de.json';
import es from './i18n/es.json';
import fr from './i18n/fr.json';
import nl from './i18n/nl.json';

/** The languages to choose from, each with its own name. */
export const LANGS = { en: 'English', it: 'Italiano', es: 'Español', fr: 'Français', de: 'Deutsch', nl: 'Nederlands' } as const;
export type Lang = keyof typeof LANGS;
export const LANG_CODES = Object.keys(LANGS) as Lang[];

export const DICTIONARIES: Record<Exclude<Lang, 'it' | 'en'>, Record<string, string>> = { es, fr, de, nl };

const KEY = 'lang';
const listeners = new Set<() => void>();

/** One of the languages of the app, else English: the language of the system does not count. */
export const knownLang = (code: string | null | undefined): Lang => LANG_CODES.find((l) => l === code) ?? 'en';

const read = () => { try { return localStorage.getItem(KEY); } catch { return null; } };
let current: Lang = knownLang(read());

export const lang = (): Lang => current;

/** The text in the current language, with `{0}`, `{1}`… replaced by the values after it. Call it while
 * rendering (never once, when a module loads). A test checks that no translation is missing. */
export function tr(it: string, en: string, ...values: (string | number)[]): string {
  const text = current === 'it' ? it : current === 'en' ? en : DICTIONARIES[current][en] ?? en;
  return values.length ? text.replace(/\{(\d)\}/g, (_, i: string) => String(values[Number(i)])) : text;
}

/** Decimal point in English, decimal comma in the other languages. */
export const decimal = (n: number | string): string => (current === 'en' ? String(n) : String(n).replace('.', ','));

/** A whole number with the thousands separated as in the current language. */
export const count = (n: number): string => n.toLocaleString(current);

/** Changes the language without keeping it: for the exported page, which has its own. */
export function showLang(l: Lang): void {
  current = l;
  if (globalThis.document) document.documentElement.lang = l;
  listeners.forEach((f) => f());
}

/** Changes the language and keeps it for the next starts. */
export function setLang(l: Lang): void {
  try { localStorage.setItem(KEY, l); } catch { /* storage unavailable */ }
  showLang(l);
}

const subscribe = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };

/** The current language; the component renders again when it changes. */
export const useLang = (): Lang => useSyncExternalStore(subscribe, lang);
