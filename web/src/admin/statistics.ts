// Numbers of the Status section: which counts belong together, and how a
// number compares with the period before.
import type { components } from '../api/schema';
import { t, type Language } from '../i18n';

export type Statistics = components['schemas']['CountStatistics'];
export type SiteKind = components['schemas']['SiteKind'];

/** The cards below the visits, in order, with the numbers each shows. */
export const GROUPS = {
  pages: ['page_home', 'page_category', 'page_tag', 'page_profile', 'page_search', 'page_custom'],
  check: ['check_asked', 'check_solved', 'check_rejected'],
  devices: ['device_phone', 'device_tablet', 'device_desktop'],
  crawlers: ['crawler_google', 'crawler_bing'],
} as const satisfies Record<string, readonly SiteKind[]>;

export type Group = keyof typeof GROUPS;

/** "+12 % against the 30 days before". Without anything to compare with, it
 * says that there was nothing. */
export function changeText(
  lang: Language,
  period: Statistics['period'],
  now: number,
  before: number,
): string {
  const than = t(lang, period === '12m' ? 'counts.before.12m' : 'counts.before.30d');
  if (before === 0) return t(lang, 'counts.change.none', { than });
  const change = new Intl.NumberFormat(lang, {
    style: 'percent',
    maximumFractionDigits: 0,
    signDisplay: 'exceptZero',
  }).format((now - before) / before);
  return t(lang, 'counts.change', { change, than });
}
