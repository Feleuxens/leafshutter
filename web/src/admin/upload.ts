// The uploader's queue: entries, their states and the batch summary. Kept
// free of browser APIs so it can be tested.

export type Status =
  'checking' | 'waiting' | 'uploading' | 'processing' | 'done' | 'duplicate' | 'error';

export const STATUSES: readonly Status[] = [
  'checking',
  'waiting',
  'uploading',
  'processing',
  'done',
  'duplicate',
  'error',
];

export interface Entry {
  key: string;
  /** Short ID of the target album. */
  album: string;
  name: string;
  size: number;
  status: Status;
  /** Bytes sent so far. */
  sent: number;
  /** The new or existing item's short ID. */
  item?: string;
  link?: string;
  /** Why the file was rejected or failed, or the duplicate message. */
  message?: string;
  /** Capture time read in the browser, as wall-clock parts. */
  localCapture?: string;
  /** Capture time from the server, once processed. */
  serverCapture?: string;
  hdr?: boolean;
  colorSpace?: string;
  thumb?: string;
}

export interface Summary {
  files: number;
  bytes: number;
  counts: Record<Status, number>;
  /** 0 to 1, by bytes: sent bytes of running uploads, all bytes of finished ones. */
  progress: number;
  /** Something is still being checked, sent or waiting to be sent. */
  busy: boolean;
}

const FINISHED: ReadonlySet<Status> = new Set(['processing', 'done', 'duplicate', 'error']);

export function summarize(entries: readonly Entry[]): Summary {
  const counts = Object.fromEntries(STATUSES.map((s) => [s, 0])) as Record<Status, number>;
  let bytes = 0;
  let sent = 0;
  for (const entry of entries) {
    counts[entry.status] += 1;
    bytes += entry.size;
    sent += FINISHED.has(entry.status) ? entry.size : Math.min(entry.sent, entry.size);
  }
  return {
    files: entries.length,
    bytes,
    counts,
    progress:
      bytes > 0
        ? sent / bytes
        : entries.length > 0 && entries.every((e) => FINISHED.has(e.status))
          ? 1
          : 0,
    busy: counts.checking + counts.waiting + counts.uploading > 0,
  };
}

/** Files worth sending: hidden files (.DS_Store and the like) are left out. */
export function wanted(name: string): boolean {
  const base = name.split('/').pop() ?? name;
  return base !== '' && !base.startsWith('.') && base !== 'Thumbs.db' && base !== 'desktop.ini';
}

/** "2026:10:18 09:01:58" (EXIF) as "2026-10-18T09:01:58", or undefined. */
export function exifDate(value: unknown): string | undefined {
  if (typeof value !== 'string') return undefined;
  const m = /^(\d{4})[:-](\d{2})[:-](\d{2})[ T](\d{2}):(\d{2}):(\d{2})/.exec(value.trim());
  if (!m || m[1] === '0000') return undefined;
  return `${m[1]}-${m[2]}-${m[3]}T${m[4]}:${m[5]}:${m[6]}`;
}

/** Whether the first bytes of a file carry a gain map (Ultra HDR, ISO
 * 21496-1, or Apple's). Detection only; the server decides later. */
export function hasGainMap(head: Uint8Array): boolean {
  const text = new TextDecoder('latin1').decode(head);
  return (
    text.includes('hdrgm:Version') ||
    text.includes('urn:iso:std:iso:ts:21496') ||
    text.includes('HDRGainMap') ||
    text.includes('apple:photo:2020:aux:hdrgainmap')
  );
}

export function formatBytes(bytes: number, lang: string): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit += 1;
  }
  const digits = unit === 0 || value >= 100 ? 0 : 1;
  return `${new Intl.NumberFormat(lang, { maximumFractionDigits: digits }).format(value)} ${units[unit]}`;
}

/** How the uploader handles files the album already has: skip them after a
 * check in this browser, before sending; skip them after the server's check,
 * once sent; or add them anyway. */
export type DuplicateMode = 'browser' | 'server' | 'add';

const DUPLICATE_MODES: readonly DuplicateMode[] = ['browser', 'server', 'add'];

/** Where to check is remembered per device: a slow computer checks on the
 * server. Adding duplicates is chosen for one batch, never remembered. */
export const DUPLICATE_MODE_KEY = 'leafshutter.upload.duplicateCheck';

export function storedDuplicateMode(stored: string | null): DuplicateMode | undefined {
  const mode = DUPLICATE_MODES.find((m) => m === stored);
  return mode === 'add' ? undefined : mode;
}
