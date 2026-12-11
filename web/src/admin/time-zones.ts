// The time zones for camera and album settings. Node on the server and each
// browser know different lists (other ICU versions, renamed zones such as
// Europe/Kiev and Europe/Kyiv), so the server and the first render in the
// browser show only the chosen zone; the browser's full list follows right
// after. Otherwise React finds other option texts than the server sent and
// gives up hydrating the form.
import { useMemo, useSyncExternalStore } from 'react';

const noSubscription = () => () => {};

/** The zones `Intl` knows, or none in an older engine. */
export function allTimeZones(): string[] {
  try {
    return Intl.supportedValuesOf('timeZone');
  } catch {
    return [];
  }
}

/** The zones to offer: `chosen` first, until the browser's list is there,
 * and always, if that list doesn't know it. */
export function zoneOptions(known: readonly string[], chosen: string | undefined): string[] {
  if (!chosen || known.includes(chosen)) return [...known];
  return [chosen, ...known];
}

export function useTimeZones(chosen?: string): string[] {
  const hydrated = useSyncExternalStore(
    noSubscription,
    () => true,
    () => false,
  );
  const known = useMemo(() => (hydrated ? allTimeZones() : []), [hydrated]);
  return useMemo(() => zoneOptions(known, chosen), [known, chosen]);
}
