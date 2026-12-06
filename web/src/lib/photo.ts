// The photo view's metadata rows, formatted for the visitor's language.
// Fields arrive already filtered by the album's metadata policy.
import type { components } from '../api/schema';
import { t, type Language } from '../i18n/public';

type Photo = components['schemas']['Photo'];

export interface MetaRow {
  label: string;
  value: string;
}

/** 0.004 → "1/250 s", 2.5 → "2.5 s". */
export function exposure(seconds: number, lang: Language): string {
  if (seconds <= 0) return '';
  if (seconds < 1) return `1/${Math.round(1 / seconds)} s`;
  return `${new Intl.NumberFormat(lang, { maximumFractionDigits: 1 }).format(seconds)} s`;
}

export function metadataRows(photo: Photo, lang: Language): MetaRow[] {
  const m = photo.metadata;
  const number = (n: number, digits = 1) =>
    new Intl.NumberFormat(lang, { maximumFractionDigits: digits }).format(n);
  const rows: MetaRow[] = [];
  if (photo.captured_date) {
    const [y, mo, d] = photo.captured_date.split('-').map(Number);
    const date = new Intl.DateTimeFormat(lang, { dateStyle: 'medium', timeZone: 'UTC' }).format(
      new Date(Date.UTC(y, mo - 1, d)),
    );
    rows.push({
      label: t(lang, 'photo.captured'),
      value: photo.captured_time ? `${date}, ${photo.captured_time}` : date,
    });
  }
  if (m.camera) rows.push({ label: t(lang, 'photo.camera'), value: m.camera });
  if (m.lens) rows.push({ label: t(lang, 'photo.lens'), value: m.lens });
  if (m.focal_length_mm)
    rows.push({ label: t(lang, 'photo.focal'), value: `${number(m.focal_length_mm, 0)} mm` });
  const settings = [
    m.aperture ? `f/${number(m.aperture)}` : '',
    m.exposure_seconds ? exposure(m.exposure_seconds, lang) : '',
    m.iso ? `ISO ${m.iso}` : '',
  ].filter(Boolean);
  if (settings.length > 0)
    rows.push({ label: t(lang, 'photo.exposure'), value: settings.join(' · ') });
  if (m.latitude != null && m.longitude != null) {
    rows.push({
      label: t(lang, 'photo.location'),
      value: `${number(m.latitude, 5)}, ${number(m.longitude, 5)}`,
    });
  }
  if (m.camera_serial) rows.push({ label: t(lang, 'photo.cameraSerial'), value: m.camera_serial });
  if (m.software) rows.push({ label: t(lang, 'photo.software'), value: m.software });
  return rows;
}

/** A notice that already says it is one: "©", "(c)" or "copyright". */
const MARKED = /©|\(c\)|copyright/i;

/**
 * The photo's copyright line: "© creator · notice". When the notice already
 * names the creator (often the site's notice is the photographer's name),
 * the notice alone, with a © if it has none.
 */
export function copyrightLine(copyright: { creator?: string | null; notice?: string | null }) {
  const creator = copyright.creator?.trim() ?? '';
  const notice = copyright.notice?.trim() ?? '';
  if (creator && notice.toLowerCase().includes(creator.toLowerCase())) {
    return MARKED.test(notice) ? notice : `© ${notice}`;
  }
  return [creator && `© ${creator}`, notice].filter(Boolean).join(' · ');
}
