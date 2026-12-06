// Metadata fields an album shows, and groups that can be removed from
// originals: their order on screen and the rules between them. The server
// decides what visitors see; this only helps choosing.
import type { components } from '../api/schema';

export type Field = components['schemas']['MetadataFieldName'];
export type Removal = components['schemas']['RemovalGroup'];

/** Every field, in the order the settings list them. */
export const FIELDS: readonly Field[] = [
  'camera',
  'lens',
  'aperture',
  'shutter',
  'iso',
  'focal_length',
  'capture_date',
  'capture_time',
  'gps_position',
  'serial_numbers',
  'software',
];

/** Fields that locate people or identify equipment; the settings mark them. */
export const SENSITIVE: ReadonlySet<Field> = new Set(['gps_position', 'serial_numbers']);

export const REMOVALS: readonly Removal[] = [
  'gps_position',
  'serial_numbers',
  'software',
  'everything',
];

/** `list` with `item` added or taken out, in the order of `all`. */
export function toggled<T>(all: readonly T[], list: readonly T[], item: T, on: boolean): T[] {
  const chosen = new Set(list);
  if (on) chosen.add(item);
  else chosen.delete(item);
  return all.filter((x) => chosen.has(x));
}

/** "Everything" includes the other groups, so it stands alone. */
export function normalizedRemovals(list: readonly Removal[]): Removal[] {
  return list.includes('everything') ? ['everything'] : REMOVALS.filter((r) => list.includes(r));
}

/** The uploader's tus metadata value: `gps_position,serial_numbers`. */
export function removalParam(list: readonly Removal[]): string {
  return normalizedRemovals(list).join(',');
}
