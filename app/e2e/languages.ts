// The interface in a given language, for the tests that go through all of them.
import type { Page } from '@playwright/test';
import de from '../src/lib/i18n/de.json' with { type: 'json' };
import es from '../src/lib/i18n/es.json' with { type: 'json' };
import fr from '../src/lib/i18n/fr.json' with { type: 'json' };
import nl from '../src/lib/i18n/nl.json' with { type: 'json' };

const DICTIONARIES: Record<string, Record<string, string>> = { es, fr, de, nl };
export const NAMES: Record<string, string> = { en: 'English', it: 'Italiano', es: 'Español', fr: 'Français', de: 'Deutsch', nl: 'Nederlands' };

/** The text of the interface, from the Italian and the English one. */
export const say = (lang: string, it: string, en: string) => (lang === 'it' ? it : lang === 'en' ? en : DICTIONARIES[lang][en]);

/** An English text of the interface that reads differently in this language. */
export const untranslated = (lang: string, text: string) => (DICTIONARIES[lang][text] ?? text) !== text;

/** Starts with the language already chosen; a later choice in the page stays. */
export const speak = (page: Page, lang: string) => page.addInitScript((l) => { if (!sessionStorage.getItem('spoken')) { localStorage.setItem('lang', l); sessionStorage.setItem('spoken', '1'); } }, lang);
