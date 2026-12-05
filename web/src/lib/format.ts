// Dates and counts for metadata lines, in the visitor's language.
import type { Album } from '../admin/albums';
import { tCount, type Language } from '../i18n/public';

/** An album's date: the event date, otherwise the capture range, for
 * example "18.–19.10.2026" (`numeric`, on the site) or "Oct 18 – 19, 2026"
 * (`short`, in the settings). Days count in UTC, as capture times are stored. */
export function albumDate(
  album: Album,
  lang: Language,
  style: 'numeric' | 'short' = 'numeric',
): string {
  const format = new Intl.DateTimeFormat(lang, {
    day: style === 'numeric' ? '2-digit' : 'numeric',
    month: style === 'numeric' ? '2-digit' : 'short',
    year: 'numeric',
    timeZone: 'UTC',
  });
  if (album.event_date) return format.format(new Date(album.event_date));
  if (!album.first_capture) return '';
  const first = new Date(album.first_capture);
  const last = new Date(album.last_capture ?? album.first_capture);
  return first.toISOString().slice(0, 10) === last.toISOString().slice(0, 10)
    ? format.format(first)
    : format.formatRange(first, last);
}

/** Date and counts, joined for a metadata line. */
export function albumMeta(album: Album, lang: Language, withVideos = true): string[] {
  const parts = [albumDate(album, lang)];
  if (album.photo_count > 0 || album.video_count === 0)
    parts.push(tCount(lang, 'count.photos', album.photo_count));
  if (withVideos && album.video_count > 0)
    parts.push(tCount(lang, 'count.videos', album.video_count));
  return parts.filter(Boolean);
}

/** A byte count for people: "0 B", "820 KB", "3.4 GB" (decimal units, as
 * operating systems show disk sizes). */
export function formatBytes(bytes: number, lang: Language): string {
  const units = ['byte', 'kilobyte', 'megabyte', 'gigabyte', 'terabyte'] as const;
  let value = Math.max(0, bytes);
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  return new Intl.NumberFormat(lang, {
    style: 'unit',
    unit: units[unit],
    unitDisplay: 'short',
    maximumFractionDigits: unit === 0 || value >= 100 ? 0 : 1,
  }).format(value);
}

/** Date and time, for example "5 Dec 2026, 14:03". */
export function dateTimeFormat(lang: Language): Intl.DateTimeFormat {
  return new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeStyle: 'short' });
}

/** A video's length as players show it: "0:07", "12:05", "1:02:03". */
export function formatDuration(seconds: number): string {
  const total = Math.max(0, Math.round(seconds));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, '0');
  return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${s}` : `${m}:${s}`;
}
