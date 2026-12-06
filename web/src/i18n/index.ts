// UI texts. German and English are maintained with the code; other languages
// come from translators as further files. Texts that public pages' scripts
// use live in `public.*.json` (see `./public`); the rest in `en.json` and
// `de.json`. Here they are one set.
import adminDe from './de.json';
import adminEn from './en.json';
import publicDe from './public.de.json';
import publicEn from './public.en.json';

const en = { ...publicEn, ...adminEn };
const de = { ...publicDe, ...adminDe };

export const messages = { en, de } as const;
export type Language = keyof typeof messages;
export type MessageKey = keyof typeof en;

/** Picks the visitor's language from `Accept-Language`, or the fallback. */
export function pickLanguage(acceptLanguage: string | null, fallback: Language = 'en'): Language {
  const preferred = (acceptLanguage ?? '')
    .split(',')
    .map((part) => {
      const [tag, ...params] = part.trim().split(';');
      const q = params.find((p) => p.trim().startsWith('q='));
      return { tag: tag.toLowerCase(), q: q ? Number(q.trim().slice(2)) : 1 };
    })
    .filter((entry) => entry.tag && !Number.isNaN(entry.q) && entry.q > 0)
    .sort((a, b) => b.q - a.q);
  for (const { tag } of preferred) {
    const base = tag.split('-')[0];
    if (base in messages) return base as Language;
  }
  return fallback;
}

/** The text for `key`, with `{name}` placeholders filled from `values`. */
export function t(
  language: Language,
  key: MessageKey,
  values: Record<string, string> = {},
): string {
  return messages[language][key].replace(
    /\{(\w+)\}/g,
    (match, name: string) => values[name] ?? match,
  );
}

export function isLanguage(value: string | undefined | null): value is Language {
  return !!value && value in messages;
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
