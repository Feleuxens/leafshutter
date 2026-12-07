// Capture time shifts (#34): the seconds the editor typed, and how a shift
// reads. Kept free of browser APIs so it can be tested.

/** Matches leafshutter_core::capture::MAX_SHIFT_SECONDS: a year and a day. */
export const MAX_SHIFT_SECONDS = 366 * 24 * 60 * 60;

/** Seconds from the fields; `later` moves the time forward. Undefined when
 * the fields are empty, not whole numbers, or add up to nothing or too much. */
export function shiftSeconds(
  later: boolean,
  hours: string,
  minutes: string,
  seconds: string,
): number | undefined {
  const parts = [hours, minutes, seconds].map((v) => (v.trim() === '' ? 0 : Number(v)));
  if (parts.some((n) => !Number.isInteger(n) || n < 0)) return undefined;
  const total = parts[0] * 3600 + parts[1] * 60 + parts[2];
  if (total === 0 || total > MAX_SHIFT_SECONDS) return undefined;
  return later ? total : -total;
}

/** "+1:05:00" or "−0:00:30": hours, minutes and seconds with a sign. */
export function formatShift(seconds: number): string {
  const sign = seconds < 0 ? '−' : '+';
  const abs = Math.abs(seconds);
  const pad = (n: number) => String(n).padStart(2, '0');
  return `${sign}${Math.floor(abs / 3600)}:${pad(Math.floor(abs / 60) % 60)}:${pad(abs % 60)}`;
}
