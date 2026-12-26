import { LANG_CODES, LANGS, type Lang } from '../lib/lang';
import type { MenuItem } from './ui';

/** The languages as menu entries, each in its own language. */
export const langItems = (current: Lang, onLang: (l: Lang) => void): MenuItem[] =>
  LANG_CODES.map((l) => ({ label: <span lang={l}>{LANGS[l]}</span>, checked: l === current, onClick: () => onLang(l) }));
