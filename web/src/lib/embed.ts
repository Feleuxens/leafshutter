// The embed script as served at /embed.js (#107): the script from
// src/embed/embed.js with the count texts of every language put in.
import code from '../embed/embed.js?raw';
import { messages } from '../i18n';

const KEYS = [
  'count.photos.one',
  'count.photos.other',
  'count.videos.one',
  'count.videos.other',
] as const;

/** The texts the embed needs, per language, keyed without `count.`. */
export function embedTexts(): Record<string, Record<string, string>> {
  return Object.fromEntries(
    Object.entries(messages).map(([lang, texts]) => [
      lang,
      Object.fromEntries(KEYS.map((key) => [key.slice('count.'.length), texts[key]])),
    ]),
  );
}

export function embedScript(): string {
  // JSON is valid JavaScript; `<` is escaped so the text never ends a tag.
  const texts = JSON.stringify(embedTexts()).replace(/</g, '\\u003c');
  return code
    .replace(/\/\* global LEAFSHUTTER_TEXTS \*\/\n/, '')
    .replace('= LEAFSHUTTER_TEXTS;', () => `= ${texts};`);
}
