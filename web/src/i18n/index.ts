// UI texts. German and English are maintained with the code; other languages
// come from translators as further files.
import de from './de.json';
import en from './en.json';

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

export function t(language: Language, key: MessageKey): string {
  return messages[language][key];
}
