// The language of the interface: Italian and English, written side by side where the text is used.
import { useSyncExternalStore } from 'react';

export type Lang = 'it' | 'en';

const KEY = 'lang';
const listeners = new Set<() => void>();

/** The language chosen in the app, else the one of the system: Italian for Italian systems, English for all the others. */
export function initialLang(saved: string | null | undefined, system: string | undefined): Lang {
  if (saved === 'it' || saved === 'en') return saved;
  return system?.toLowerCase().startsWith('it') ? 'it' : 'en';
}

const read = () => { try { return localStorage.getItem(KEY); } catch { return null; } };
let current: Lang = initialLang(read(), globalThis.navigator?.language);

export const lang = (): Lang => current;

/** `it` or `en`, by the current language. Call it while rendering (never once, when a module loads). */
export const tr = (it: string, en: string): string => (current === 'it' ? it : en);

/** Decimal comma in Italian, decimal point in English. */
export const decimal = (n: number | string): string => (current === 'it' ? String(n).replace('.', ',') : String(n));

export function setLang(l: Lang): void {
  current = l;
  try { localStorage.setItem(KEY, l); } catch { /* storage unavailable */ }
  if (globalThis.document) document.documentElement.lang = l;
  listeners.forEach((f) => f());
}

const subscribe = (f: () => void) => { listeners.add(f); return () => { listeners.delete(f); }; };

/** The current language; the component renders again when it changes. */
export const useLang = (): Lang => useSyncExternalStore(subscribe, lang);
