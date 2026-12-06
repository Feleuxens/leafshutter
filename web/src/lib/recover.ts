// Larger images and videos behind the bot check. Thumbnails up to the preview size
// load for everyone; larger sizes answer 403 until the browser has solved
// the check. Pages that don't ask for the check themselves (start page,
// categories, tags, search, profiles), and pages open longer than the
// check's cookie lasts, can then show broken images. Instead, when a media
// image fails with 403, the page solves the check in the background, once,
// and loads the failed images again. No reload, nothing to click. Videos do
// the same through [`recoverable`] (see `VideoPlayer.tsx`).

/** What recovery needs from an image: its URL and how to load it again. */
export interface Failed {
  url: string;
  reload(): void;
}

interface Deps {
  /** The status a HEAD request for `url` gets. */
  status(url: string): Promise<number>;
  /** Solves the check; whether it worked. */
  solve(): Promise<boolean>;
}

/** Each image is retried this often at most, so a page never loops. */
export const MAX_RETRIES = 1;

/** Whether `url` is a photo's or video's media file on this site, the only
 * files behind the check. Site assets and avatars aren't. */
export function isMediaUrl(url: string, origin: string): boolean {
  try {
    const parsed = new URL(url, origin);
    return (
      parsed.origin === origin &&
      parsed.pathname.startsWith('/media/') &&
      !parsed.pathname.startsWith('/media/site/') &&
      !parsed.pathname.startsWith('/media/avatars/')
    );
  } catch {
    return false;
  }
}

/** Whether loading `url` again can work: the check was the reason it
 * failed (403) and is solved now, or it was solved meanwhile (2xx). Other
 * failures (404, 500, the network) stay failures. */
export async function recoverable(url: string, { status, solve }: Deps): Promise<boolean> {
  let code: number;
  try {
    code = await status(url);
  } catch {
    return false;
  }
  if (code === 403) return solve();
  return code >= 200 && code < 300;
}

/** The status of a HEAD request for `url`, with the visitor's cookies. */
export async function headStatus(url: string): Promise<number> {
  return (await fetch(url, { method: 'HEAD', credentials: 'same-origin' })).status;
}

/** Collects failed images and, for each batch, finds out whether the check
 * is the reason: then solves it and loads them again. */
export function recovery({ status, solve }: Deps) {
  let pending: Failed[] = [];
  let batch: Promise<void> | undefined;

  async function run(): Promise<void> {
    // Images failing together share one answer.
    await Promise.resolve();
    const failed = pending;
    pending = [];
    batch = undefined;
    if (failed.length === 0) return;
    if (!(await recoverable(failed[0].url, { status, solve }))) return;
    for (const image of failed) image.reload();
  }

  return {
    /** An image failed to load; returns the batch it is in. */
    failed(image: Failed): Promise<void> {
      pending.push(image);
      batch ??= run();
      return batch;
    },
  };
}

/** Loads an <img> (and the <source>s of its <picture>) again: setting the
 * same values makes the browser select and fetch the image anew. */
export function reloadImage(img: HTMLImageElement): void {
  const picture = img.parentElement?.tagName === 'PICTURE' ? img.parentElement : null;
  for (const source of picture?.querySelectorAll('source') ?? []) {
    const srcset = source.srcset;
    source.srcset = '';
    source.srcset = srcset;
  }
  const { srcset, src } = img;
  if (srcset) {
    img.srcset = '';
    img.srcset = srcset;
  }
  img.src = '';
  img.src = src;
}

/** Watches the page for media images that fail, for the whole visit. */
export function installImageRecovery(doc: Document, solve: () => Promise<boolean>): void {
  const origin = doc.location.origin;
  const recover = recovery({ status: headStatus, solve });
  const retry = (img: HTMLImageElement) => {
    const url = img.currentSrc || img.src;
    const tries = Number(img.dataset.lsRetries ?? '0');
    if (!isMediaUrl(url, origin) || tries >= MAX_RETRIES) return;
    img.dataset.lsRetries = String(tries + 1);
    void recover.failed({ url, reload: () => reloadImage(img) });
  };
  // `error` doesn't bubble; capturing sees it for every image.
  doc.addEventListener(
    'error',
    (event) => {
      if (event.target instanceof HTMLImageElement) retry(event.target);
    },
    true,
  );
  // Images that failed before this script ran.
  for (const img of doc.images) {
    if (img.complete && img.naturalWidth === 0 && (img.currentSrc || img.src)) retry(img);
  }
}
