// The uploader: target album, camera time zone, duplicate handling and
// metadata to remove above a drop zone; below, the queue with each file's state. Files go to tusd as
// resumable uploads (tus), several at a time, starting as soon as they are
// added. Capture time, HDR and colour space are read in the browser first and
// replaced by the server's values once the file is processed. Unless the
// photographer chooses otherwise, each file's checksum is computed here first
// and files the album already has are never sent.
import exifr from 'exifr';
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ChangeEvent,
  type DragEvent,
} from 'react';
import * as tus from 'tus-js-client';

import { sha256 } from '../../admin/checksum';
import {
  DUPLICATE_MODE_KEY,
  exifDate,
  formatBytes,
  hasGainMap,
  STATUSES,
  storedDuplicateMode,
  summarize,
  wanted,
  type DuplicateMode,
  type Entry,
  type Status,
} from '../../admin/upload';
import type { Level } from '../../admin/albums';
import { useLeaveWarning } from '../../admin/draft';
import { removalParam, type Removal } from '../../admin/metadata';
import { browserApi, csrf, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { picture, type Image } from '../../lib/images';
import { noticeFrom, noticeText } from '../../lib/notice';
import { RemovalChoices } from './MetadataChoices';

type UploadResult = components['schemas']['UploadResult'];

export interface UploadAlbum {
  id: string;
  label: string;
  timeZone: string | null;
}

interface Props {
  lang: Language;
  albums: UploadAlbum[];
  album?: string;
  /** Metadata removed from originals unless changed for the batch. */
  removeDefault: Removal[];
}

/** Uploads running at the same time. */
const PARALLEL = 3;
/** Checksums asked about in one request, at most. */
const CHECK_BATCH = 50;
/** Polling for processed files. */
const POLL_MS = 2000;
/** An upload without progress for this long is restarted from the server's
 * offset: a connection can hang without failing, for example when a phone
 * switches networks. */
const STALL_MS = 30_000;
const NEW_ALBUM = '__new__';
/** The upload target for photos without an album (the API's word). */
const UNFILED = 'none';
// Private first: a new album stays hidden unless the photographer chooses otherwise.
const LEVELS: Level[] = ['private', 'unlisted', 'public'];

interface Job {
  file: File;
  album: string;
  timeZone: string;
  duplicates: DuplicateMode;
  remove: Removal[];
}

/** A file whose checksum is known, waiting for the server's answer. */
interface Hashed {
  key: string;
  sum: string;
}

/** For values that never change after the component starts. */
const noSubscription = () => () => {};

export function Uploader({
  lang,
  albums: initialAlbums,
  album: initialAlbum,
  removeDefault,
}: Props) {
  const tr = useCallback(
    (key: MessageKey, values?: Record<string, string>) => t(lang, key, values),
    [lang],
  );
  const [albums, setAlbums] = useState(initialAlbums);
  const [album, setAlbum] = useState(initialAlbum ?? initialAlbums[0]?.id ?? UNFILED);
  const [newTitle, setNewTitle] = useState('');
  const [newLevel, setNewLevel] = useState<Level>('private');
  const [albumError, setAlbumError] = useState<string>();
  const [timeZone, setTimeZone] = useState('');
  const [duplicates, setDuplicates] = useState<DuplicateMode>('browser');
  const [remove, setRemove] = useState<Removal[]>(removeDefault);
  const [entries, setEntries] = useState<Entry[]>([]);
  const [dragging, setDragging] = useState(false);
  // The page is rendered on the server: until this component runs, a choice
  // made in the selects would be reset when it takes over, so they wait.
  const ready = useSyncExternalStore(
    noSubscription,
    () => true,
    () => false,
  );
  useEffect(() => {
    let stored: string | null = null;
    try {
      stored = window.localStorage.getItem(DUPLICATE_MODE_KEY);
    } catch {
      // Storage blocked: start with the default.
    }
    const mode = storedDuplicateMode(stored);
    // eslint-disable-next-line react-hooks/set-state-in-effect -- the server renders the default
    if (mode) setDuplicates(mode);
  }, []);
  const chooseDuplicates = (mode: DuplicateMode) => {
    setDuplicates(mode);
    if (mode === 'add') return;
    try {
      window.localStorage.setItem(DUPLICATE_MODE_KEY, mode);
    } catch {
      // Not remembered; the choice still applies to this page.
    }
  };
  const jobs = useRef(new Map<string, Job>());
  const running = useRef(new Set<string>());
  const waiting = useRef<string[]>([]);
  /** Files whose checksum is still to be computed, one at a time. */
  const toHash = useRef<string[]>([]);
  const hashing = useRef(false);
  const hashed = useRef<Hashed[]>([]);
  const counter = useRef(0);
  const filePicker = useRef<HTMLInputElement>(null);
  /** Starts the next waiting uploads; set once `pump` exists. */
  const next = useRef<() => void>(() => {});
  const folderPicker = useRef<HTMLInputElement>(null);

  const zones = useMemo(() => {
    try {
      return Intl.supportedValuesOf('timeZone');
    } catch {
      return [];
    }
  }, []);
  const chosen = albums.find((a) => a.id === album);
  const summary = summarize(entries);

  const update = useCallback((key: string, change: Partial<Entry>) => {
    setEntries((list) => list.map((e) => (e.key === key ? { ...e, ...change } : e)));
  }, []);

  // --- Sending -------------------------------------------------------------

  const finish = useCallback(
    (key: string, result: UploadResult | undefined, fallback?: string) => {
      if (!result) {
        update(key, { status: 'error', message: fallback ?? tr('upload.error.unknown') });
      } else if (result.status === 'accepted') {
        update(key, { status: 'processing', item: result.item, link: result.link });
      } else if (result.status === 'duplicate') {
        setEntries((list) =>
          list.map((e) =>
            e.key === key
              ? {
                  ...e,
                  status: 'duplicate',
                  item: result.item,
                  link: result.link,
                  message: noticeText(lang, result),
                }
              : e,
          ),
        );
      } else {
        update(key, { status: 'error', message: noticeText(lang, result) });
      }
    },
    [lang, tr, update],
  );

  const pump = useCallback(() => {
    while (running.current.size < PARALLEL && waiting.current.length > 0) {
      const key = waiting.current.shift()!;
      const job = jobs.current.get(key);
      if (!job) continue;
      running.current.add(key);
      void send(key, job);
    }

    async function send(key: string, job: Job) {
      let lastProgress = Date.now();
      let watchdog = 0;
      const done = () => {
        window.clearInterval(watchdog);
        running.current.delete(key);
        next.current();
      };
      const metadata: Record<string, string> = {
        album: job.album,
        filename: job.file.name,
        filetype: job.file.type,
        lastModified: String(job.file.lastModified),
        duplicates: job.duplicates === 'add' ? 'add' : 'skip',
      };
      if (job.timeZone) metadata.timeZone = job.timeZone;
      if (job.remove.length > 0) metadata.removeMetadata = removalParam(job.remove);
      update(key, { status: 'uploading' });
      const token = await csrf();
      const upload = new tus.Upload(job.file, {
        endpoint: '/upload/',
        metadata,
        headers: { 'X-CSRF-Token': token },
        chunkSize: 32 * 1024 * 1024,
        // Keep trying through dropped connections; tusd keeps what arrived.
        retryDelays: [0, 1000, 3000, 5000, 10000, 20000, 30000, 60000, 60000, 60000],
        storeFingerprintForResuming: true,
        removeFingerprintOnSuccess: true,
        onShouldRetry(error) {
          const status = error.originalResponse?.getStatus() ?? 0;
          // Rejections by the server are final; network trouble is not.
          return status === 0 || status === 409 || status === 423 || status >= 500;
        },
        onProgress(sent) {
          lastProgress = Date.now();
          update(key, { sent });
        },
        async onSuccess(payload) {
          let result: UploadResult | undefined;
          try {
            result = JSON.parse(payload.lastResponse.getBody()) as UploadResult;
          } catch {
            // The last answer got lost (the upload was finished by a retry):
            // ask the server what happened.
            const id = upload.url?.split('/').pop();
            if (id) {
              const { data } = await browserApi().GET('/api/v1/uploads/{id}', {
                params: { path: { id } },
              });
              result = data;
            }
          }
          finish(key, result);
          done();
        },
        onError(error) {
          const body = (error as tus.DetailedError).originalResponse?.getBody();
          const notice = noticeFrom(body);
          finish(key, undefined, notice ? noticeText(lang, notice) : tr('upload.error.network'));
          done();
        },
      });
      try {
        const previous = await upload.findPreviousUploads();
        if (previous.length > 0) upload.resumeFromPreviousUpload(previous[0]);
      } catch {
        // No stored uploads; start fresh.
      }
      upload.start();
      watchdog = window.setInterval(() => {
        if (Date.now() - lastProgress < STALL_MS) return;
        lastProgress = Date.now();
        // Drop the hanging request (the upload stays on the server), then
        // ask for the offset and continue.
        void upload.abort(false).then(() => upload.start());
      }, 5000);
    }
  }, [finish, lang, tr, update]);

  useEffect(() => {
    next.current = pump;
  }, [pump]);

  // --- Skipping files the album already has ---------------------------------

  /** Asks the server which of the hashed files their album already has.
   * Those are done; the others join the upload queue. A failed request
   * sends them all: the server checks again after each upload. */
  const askServer = useCallback(async () => {
    const batch = hashed.current.splice(0);
    const byAlbum = new Map<string, Hashed[]>();
    for (const file of batch) {
      const album = jobs.current.get(file.key)?.album;
      if (album) byAlbum.set(album, [...(byAlbum.get(album) ?? []), file]);
    }
    for (const [album, files] of byAlbum) {
      const { data } = await browserApi()
        .POST('/api/v1/uploads/duplicates', {
          params: { header: await csrfHeader() },
          body: { album, sha256: files.map((f) => f.sum) },
        })
        .catch(() => ({ data: undefined }));
      const known = new Map((data ?? []).map((k) => [k.sha256, k]));
      for (const { key, sum } of files) {
        const existing = known.get(sum);
        if (!existing) {
          waiting.current.push(key);
          update(key, { status: 'waiting' });
          continue;
        }
        const filename = jobs.current.get(key)?.file.name ?? '';
        jobs.current.delete(key);
        update(key, {
          status: 'duplicate',
          item: existing.item,
          link: existing.link,
          message: noticeText(lang, {
            code: 'duplicate_file',
            message: `${filename} is identical to a file already in this album`,
            params: { filename },
          }),
        });
      }
      next.current();
    }
  }, [lang, update]);

  /** Computes checksums one file at a time and asks the server in batches:
   * as soon as uploads run out of work, or a batch is full. */
  const hashNext = useCallback(async () => {
    if (hashing.current) return;
    hashing.current = true;
    try {
      while (toHash.current.length > 0) {
        const key = toHash.current.shift()!;
        const job = jobs.current.get(key);
        if (!job) continue;
        const sum = await sha256(job.file).catch(() => undefined);
        if (sum) {
          hashed.current.push({ key, sum });
        } else {
          // Not readable here: send it, the server checks.
          waiting.current.push(key);
          update(key, { status: 'waiting' });
          next.current();
        }
        const idle = running.current.size < PARALLEL && waiting.current.length === 0;
        if (
          hashed.current.length >= CHECK_BATCH ||
          (hashed.current.length > 0 && (idle || toHash.current.length === 0))
        ) {
          void askServer();
        }
      }
    } finally {
      hashing.current = false;
    }
  }, [askServer, update]);

  // --- Reading files in the browser -----------------------------------------

  const inspect = useCallback(
    async (key: string, file: File) => {
      try {
        const head = new Uint8Array(await file.slice(0, 512 * 1024).arrayBuffer());
        const hdr = hasGainMap(head);
        const tags = (await exifr
          .parse(file, {
            tiff: true,
            exif: true,
            icc: true,
            xmp: false,
            iptc: false,
            reviveValues: false,
            pick: ['DateTimeOriginal', 'CreateDate', 'ProfileDescription'],
          })
          .catch(() => undefined)) as Record<string, unknown> | undefined;
        update(key, {
          hdr,
          localCapture: exifDate(tags?.DateTimeOriginal) ?? exifDate(tags?.CreateDate),
          colorSpace:
            typeof tags?.ProfileDescription === 'string' ? tags.ProfileDescription : undefined,
        });
      } catch {
        // Not readable here; the server reads it anyway.
      }
    },
    [update],
  );

  const thumbQueue = useRef(Promise.resolve());
  const thumbnail = useCallback(
    (key: string, file: File) => {
      if (!file.type.startsWith('image/') && !/\.(heic|heif)$/i.test(file.name)) return;
      // One at a time, so a folder of large photos doesn't fill the memory.
      thumbQueue.current = thumbQueue.current.then(async () => {
        let url: string | undefined;
        try {
          const bitmap = await createImageBitmap(file, {
            resizeWidth: 112,
            resizeQuality: 'medium',
          });
          const canvas = document.createElement('canvas');
          canvas.width = bitmap.width;
          canvas.height = bitmap.height;
          canvas.getContext('2d')?.drawImage(bitmap, 0, 0);
          bitmap.close();
          const blob = await new Promise<Blob | null>((resolve) =>
            canvas.toBlob(resolve, 'image/jpeg', 0.8),
          );
          if (blob) url = URL.createObjectURL(blob);
        } catch {
          // HEIC outside Safari: the embedded EXIF thumbnail, if there is one.
          url = await exifr.thumbnailUrl(file).catch(() => undefined);
        }
        if (url) update(key, { thumb: url });
      });
    },
    [update],
  );

  // --- Adding files ----------------------------------------------------------

  const add = useCallback(
    (files: File[]) => {
      const target = album;
      if (!target || target === NEW_ALBUM) {
        setAlbumError(tr('upload.album.required'));
        return;
      }
      const fresh: Entry[] = [];
      for (const file of files) {
        if (!wanted(file.webkitRelativePath || file.name)) continue;
        counter.current += 1;
        const key = `f${counter.current}`;
        jobs.current.set(key, { file, album: target, timeZone, duplicates, remove });
        const check = duplicates === 'browser';
        (check ? toHash : waiting).current.push(key);
        fresh.push({
          key,
          album: target,
          name: file.name,
          size: file.size,
          status: check ? 'checking' : 'waiting',
          sent: 0,
        });
      }
      if (fresh.length === 0) return;
      setEntries((list) => [...list, ...fresh]);
      for (const entry of fresh) {
        const file = jobs.current.get(entry.key)!.file;
        void inspect(entry.key, file);
        thumbnail(entry.key, file);
      }
      pump();
      void hashNext();
    },
    [album, duplicates, hashNext, inspect, pump, remove, thumbnail, timeZone, tr],
  );

  const onDrop = useCallback(
    async (event: DragEvent<HTMLElement>) => {
      event.preventDefault();
      setDragging(false);
      const items = [...event.dataTransfer.items];
      const entriesApi = items
        .map((i) => i.webkitGetAsEntry?.())
        .filter(Boolean) as FileSystemEntry[];
      if (entriesApi.length === 0) {
        add([...event.dataTransfer.files]);
        return;
      }
      add(await readEntries(entriesApi));
    },
    [add],
  );

  useEffect(() => {
    const onPaste = (event: ClipboardEvent) => {
      const files = [...(event.clipboardData?.files ?? [])];
      if (files.length === 0) return;
      // Pasting into a text field stays a text paste.
      const target = event.target;
      if (target instanceof Element && target.closest('input, textarea')) return;
      event.preventDefault();
      add(files);
    };
    window.addEventListener('paste', onPaste);
    return () => window.removeEventListener('paste', onPaste);
  }, [add]);

  // Leaving while files are still being sent loses them: ask first.
  useLeaveWarning(summary.busy);

  // --- Processing ------------------------------------------------------------

  const processingAlbums = useMemo(() => {
    const set = new Set<string>();
    for (const entry of entries) {
      if (entry.status === 'processing') set.add(entry.album);
    }
    return [...set].sort().join(',');
  }, [entries]);

  useEffect(() => {
    if (!processingAlbums) return;
    let stopped = false;
    const poll = async () => {
      for (const id of processingAlbums.split(',')) {
        const { data } = await (
          id === UNFILED
            ? browserApi().GET('/api/v1/unfiled-media')
            : browserApi().GET('/api/v1/albums/{id}/media', { params: { path: { id } } })
        ).catch(() => ({ data: undefined }));
        if (!data || stopped) continue;
        const byId = new Map(data.map((item) => [item.id, item]));
        setEntries((list) =>
          list.map((entry) => {
            const item = entry.item ? byId.get(entry.item) : undefined;
            if (entry.status !== 'processing' || !item?.processed) return entry;
            return {
              ...entry,
              status: 'done',
              serverCapture: item.captured_at ?? undefined,
              colorSpace: item.color_space ?? entry.colorSpace,
              thumb: thumbFrom(item.image) ?? entry.thumb,
            };
          }),
        );
      }
    };
    const timer = window.setInterval(() => void poll(), POLL_MS);
    void poll();
    return () => {
      stopped = true;
      window.clearInterval(timer);
    };
  }, [processingAlbums]);

  // --- New album inline -----------------------------------------------------

  async function createAlbum() {
    const title = newTitle.trim();
    if (!title) {
      setAlbumError(tr('admin.newAlbum.titleRequired'));
      return;
    }
    setAlbumError(undefined);
    const { data } = await browserApi()
      .POST('/api/v1/albums', {
        params: { header: await csrfHeader() },
        body: { title, visibility: newLevel },
      })
      .catch(() => ({ data: undefined }));
    if (!data) {
      setAlbumError(tr('admin.newAlbum.failed'));
      return;
    }
    setAlbums((list) => [
      { id: data.id, label: data.title, timeZone: data.time_zone ?? null },
      ...list,
    ]);
    setAlbum(data.id);
    setNewTitle('');
    setNewLevel('private');
  }

  // --- Rendering -------------------------------------------------------------

  const albumZone = chosen?.timeZone;
  const displayZone = timeZone || albumZone || undefined;
  const formatCapture = (entry: Entry) => {
    try {
      if (entry.serverCapture) {
        return new Intl.DateTimeFormat(lang, {
          dateStyle: 'medium',
          timeStyle: 'medium',
          timeZone: displayZone,
        }).format(new Date(entry.serverCapture));
      }
      if (entry.localCapture) {
        return new Intl.DateTimeFormat(lang, {
          dateStyle: 'medium',
          timeStyle: 'medium',
          timeZone: 'UTC',
        }).format(new Date(`${entry.localCapture}Z`));
      }
    } catch {
      // Unknown zone: no time shown.
    }
    return undefined;
  };

  const statusLabel = (entry: Entry): string => {
    switch (entry.status) {
      case 'uploading':
        return entry.size > 0
          ? `${Math.floor((entry.sent / entry.size) * 100)} %`
          : tr('upload.status.uploading');
      default:
        return tr(`upload.status.${entry.status}`);
    }
  };

  return (
    <div className="ls-upload">
      <div className="ls-upload-options">
        <label className="ls-field">
          <span className="ls-field-label">{tr('upload.album')}</span>
          <select
            value={album}
            disabled={!ready}
            onChange={(e) => {
              setAlbum(e.target.value);
              setAlbumError(undefined);
            }}
          >
            {albums.map((a) => (
              <option key={a.id} value={a.id}>
                {a.label}
              </option>
            ))}
            <option value={UNFILED}>{tr('upload.album.none')}</option>
            <option value={NEW_ALBUM}>{tr('upload.album.new')}</option>
          </select>
          {album === UNFILED && (
            <span className="ls-field-hint">{tr('upload.album.noneHint')}</span>
          )}
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('upload.timeZone')}</span>
          <select value={timeZone} disabled={!ready} onChange={(e) => setTimeZone(e.target.value)}>
            <option value="">
              {albumZone
                ? tr('upload.timeZone.album', { zone: albumZone })
                : tr('upload.timeZone.default')}
            </option>
            {zones.map((zone) => (
              <option key={zone} value={zone}>
                {zone}
              </option>
            ))}
          </select>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('upload.duplicates')}</span>
          <select
            value={duplicates}
            disabled={!ready}
            onChange={(e) => chooseDuplicates(e.target.value as DuplicateMode)}
          >
            <option value="browser">{tr('upload.duplicates.browser')}</option>
            <option value="server">{tr('upload.duplicates.server')}</option>
            <option value="add">{tr('upload.duplicates.add')}</option>
          </select>
          <span className="ls-field-hint">{tr(`upload.duplicates.${duplicates}Hint`)}</span>
        </label>
      </div>
      <div className="ls-upload-removal">
        <RemovalChoices
          lang={lang}
          label={tr('upload.remove')}
          value={remove}
          disabled={!ready}
          onChange={setRemove}
        />
        <p className="ls-field-hint">{tr('upload.removeHint')}</p>
      </div>

      {album === NEW_ALBUM && (
        <form
          className="ls-upload-new"
          onSubmit={(e) => {
            e.preventDefault();
            void createAlbum();
          }}
        >
          <label className="ls-field">
            <span className="ls-field-label">{tr('admin.newAlbum.titleLabel')}</span>
            <input
              value={newTitle}
              onChange={(e) => setNewTitle(e.target.value)}
              maxLength={200}
              autoFocus
            />
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('settings.visibility')}</span>
            <select value={newLevel} onChange={(e) => setNewLevel(e.target.value as Level)}>
              {LEVELS.map((level) => (
                <option key={level} value={level}>
                  {tr(`level.${level}`)}
                </option>
              ))}
            </select>
          </label>
          <button className="ls-button ls-button--secondary" type="submit">
            {tr('admin.newAlbum.create')}
          </button>
          <p className="ls-field-hint">
            {newLevel === 'private'
              ? tr('admin.newAlbum.hint')
              : `${tr(`settings.level.${newLevel}`)} ${tr(
                  newLevel === 'public' ? 'upload.album.publicNow' : 'upload.album.unlistedLink',
                )}`}
          </p>
        </form>
      )}
      <p className="ls-form-error" role="alert">
        {albumError}
      </p>

      <section
        className="ls-dropzone"
        data-dragging={dragging || undefined}
        onDragOver={(e) => {
          e.preventDefault();
          setDragging(true);
        }}
        onDragLeave={(e) => {
          if (e.currentTarget === e.target) setDragging(false);
        }}
        onDrop={(e) => void onDrop(e)}
        aria-label={tr('upload.drop')}
      >
        <svg className="ls-dropzone-icon" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M12 15V4m0 0-4 4m4-4 4 4M5 15v3a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-3" />
        </svg>
        <p className="ls-dropzone-title">{tr('upload.drop')}</p>
        <p className="ls-dropzone-hint">{tr('upload.formats')}</p>
        <div className="ls-admin-actions">
          <button
            className="ls-button ls-button--primary"
            type="button"
            disabled={!ready}
            onClick={() => filePicker.current?.click()}
          >
            {tr('upload.chooseFiles')}
          </button>
          <button
            className="ls-button ls-button--secondary"
            type="button"
            disabled={!ready}
            onClick={() => folderPicker.current?.click()}
          >
            {tr('upload.chooseFolder')}
          </button>
        </div>
        <input
          ref={filePicker}
          type="file"
          multiple
          hidden
          accept="image/*,video/*,.heic,.heif"
          onChange={(e: ChangeEvent<HTMLInputElement>) => {
            add([...(e.target.files ?? [])]);
            e.target.value = '';
          }}
        />
        <input
          ref={folderPicker}
          type="file"
          multiple
          hidden
          {...{ webkitdirectory: '' }}
          onChange={(e: ChangeEvent<HTMLInputElement>) => {
            add([...(e.target.files ?? [])]);
            e.target.value = '';
          }}
        />
      </section>

      {entries.length > 0 && (
        <section className="ls-queue" aria-label={tr('upload.queue')}>
          <header className="ls-queue-head">
            <p className="ls-queue-total">
              {tr('upload.total', {
                files: new Intl.NumberFormat(lang).format(summary.files),
                size: formatBytes(summary.bytes, lang),
              })}
            </p>
            <ul className="ls-queue-counts" aria-live="polite">
              {STATUSES.filter((s) => summary.counts[s] > 0).map((s) => (
                <li key={s} className={`ls-status ls-status--${s}`}>
                  {summary.counts[s]} {tr(`upload.status.${s}`)}
                </li>
              ))}
            </ul>
          </header>
          <div
            className="ls-progress"
            role="progressbar"
            aria-label={tr('upload.progress')}
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(summary.progress * 100)}
          >
            <span style={{ width: `${summary.progress * 100}%` }} />
          </div>
          <ul className="ls-queue-list">
            {entries.map((entry) => {
              const capture = formatCapture(entry);
              const details = [
                capture && tr('upload.captured', { time: capture }),
                entry.hdr && tr('upload.hdr'),
                entry.colorSpace,
              ].filter(Boolean);
              return (
                <li key={entry.key} className="ls-queue-row" data-status={entry.status}>
                  <span
                    className="ls-thumb ls-queue-thumb"
                    style={entry.thumb ? { backgroundImage: `url(${entry.thumb})` } : undefined}
                  />
                  <div className="ls-queue-file">
                    <span className="ls-queue-name">{entry.name}</span>
                    <span className="ls-queue-details">
                      {entry.status === 'error' || entry.status === 'duplicate'
                        ? entry.message
                        : details.join(' · ') || formatBytes(entry.size, lang)}
                      {entry.status === 'duplicate' && entry.link && (
                        <>
                          {' · '}
                          <a href={entry.link}>{tr('upload.duplicate.open')}</a>
                        </>
                      )}
                    </span>
                  </div>
                  <div className="ls-queue-state">
                    <span className={`ls-status ls-status--${entry.status}`}>
                      {statusLabel(entry)}
                    </span>
                    <span className="ls-progress ls-progress--row" aria-hidden="true">
                      <span style={{ width: `${rowProgress(entry) * 100}%` }} />
                    </span>
                  </div>
                </li>
              );
            })}
          </ul>
        </section>
      )}
    </div>
  );
}

function rowProgress(entry: Entry): number {
  if (entry.status === 'checking' || entry.status === 'waiting' || entry.status === 'error') {
    return 0;
  }
  if (entry.status === 'uploading') return entry.size > 0 ? entry.sent / entry.size : 0;
  return 1;
}

function thumbFrom(image: Image | null | undefined): string | undefined {
  const p = image ? picture(image) : undefined;
  return p?.src;
}

/** Every file in dropped files and folders, recursively. */
async function readEntries(entries: FileSystemEntry[]): Promise<File[]> {
  const files: File[] = [];
  const walk = async (entry: FileSystemEntry): Promise<void> => {
    if (entry.isFile) {
      const file = await new Promise<File>((resolve, reject) =>
        (entry as FileSystemFileEntry).file(resolve, reject),
      );
      files.push(file);
    } else if (entry.isDirectory) {
      const reader = (entry as FileSystemDirectoryEntry).createReader();
      // readEntries returns batches until an empty one.
      for (;;) {
        const batch = await new Promise<FileSystemEntry[]>((resolve, reject) =>
          reader.readEntries(resolve, reject),
        );
        if (batch.length === 0) break;
        for (const child of batch) await walk(child);
      }
    }
  };
  for (const entry of entries) await walk(entry);
  return files;
}

export type { Status };
