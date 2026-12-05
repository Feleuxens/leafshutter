// Categories as the web app shows them: a name in the visitor's language.
import type { Language } from '../i18n';

/** The name in `lang`, else in English, else any. */
export function categoryName(names: Record<string, string>, lang: Language): string {
  return names[lang] ?? names.en ?? Object.values(names)[0] ?? '';
}

/** The description in `lang`, else in English; empty without one. */
export function categoryDescription(descriptions: Record<string, string>, lang: Language): string {
  return descriptions[lang] ?? descriptions.en ?? '';
}
