// The texts public pages' scripts use, in their own files (`public.en.json`,
// `public.de.json`), so visitors' browsers load only these instead of every
// admin text. Server-rendered pages and the admin area use `./index`, which
// has all texts. A public script that needs a new text: add it to both
// public files.
import type { Language } from './index';
import de from './public.de.json';
import en from './public.en.json';

const messages = { en, de } as const;
export type PublicKey = keyof typeof en;
export type { Language };

/** The text for `key`, with `{name}` placeholders filled from `values`. */
export function t(language: Language, key: PublicKey, values: Record<string, string> = {}): string {
  return messages[language][key].replace(
    /\{(\w+)\}/g,
    (match, name: string) => values[name] ?? match,
  );
}

/** A counted text, from `{key}.one` or `{key}.other` by the language's rules. */
export function tCount(
  language: Language,
  key: 'count.photos' | 'count.videos' | 'count.views' | 'count.downloads' | 'count.shares',
  count: number,
): string {
  const form = new Intl.PluralRules(language).select(count) === 'one' ? 'one' : 'other';
  return t(language, `${key}.${form}`, { count: new Intl.NumberFormat(language).format(count) });
}
