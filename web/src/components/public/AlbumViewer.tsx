// The album's photos, and the photo view over them. Opening a photo pushes
// its own URL; moving between photos replaces it, so Back closes the view
// and returns to the album where the visitor left it. Without JavaScript the
// tiles are plain links to the photo pages.
import { lazy, Suspense, useCallback, useEffect, useRef, useState } from 'react';

import { browserApi } from '../../api/browser';
import { t, type Language } from '../../i18n/public';
import { report } from '../../lib/count';
import { urlFor } from '../../lib/images';
import { PhotoGrid, type Item } from './PhotoGrid';
import type { Photo } from './PhotoView';

// The photo view (with the video player) loads when a photo is first opened,
// not with the album page: the page stays within its JavaScript budget.
const loadPhotoView = () => import('./PhotoView');
const PhotoView = lazy(() => loadPhotoView().then((m) => ({ default: m.PhotoView })));

interface Props {
  album: string;
  albumTitle: string;
  secret?: string;
  items: Item[];
  pageSize: number;
  pages: number;
  hasMore: boolean;
  total: number;
  base: string;
  lang: Language;
  endless?: boolean;
  /** Masonry columns instead of justified rows. */
  masonry?: boolean;
  /** The signed-in user may change the album: the photo view offers the trash. */
  canTrash?: boolean;
}

interface Open {
  id: string;
  photo?: Photo;
  failed?: boolean;
}

const MARK = 'ls-photo';

export function AlbumViewer(props: Props) {
  const { album, albumTitle, secret, base, lang, canTrash } = props;
  const [open, setOpen] = useState<Open | null>(null);
  const [removed, setRemoved] = useState<ReadonlySet<string>>(new Set());
  const items = useRef<Item[]>(props.items);
  const loadMore = useRef<(() => Promise<Item[]>) | null>(null);
  const dialog = useRef<HTMLDivElement>(null);
  const cache = useRef(new Map<string, Photo>());
  /** Where closing returns to without history: the album as it was. */
  const [back, setBack] = useState('');

  const fetchPhoto = useCallback(
    async (id: string): Promise<Photo | undefined> => {
      const cached = cache.current.get(id);
      if (cached) return cached;
      const { data } = await browserApi()
        .GET('/api/v1/albums/{id}/media/{item}', {
          params: { path: { id: album, item: id }, query: { secret } },
        })
        .catch(() => ({ data: undefined }));
      if (data) cache.current.set(id, data);
      return data;
    },
    [album, secret],
  );

  // Neighbours: their data and their image, so moving feels instant.
  const preload = useCallback(
    (photo: Photo) => {
      const width = Math.round(window.innerWidth * (window.devicePixelRatio || 1));
      for (const id of [photo.previous, photo.next]) {
        if (!id) continue;
        const item = items.current.find((i) => i.id === id);
        const url = item?.image ? urlFor(item.image, width) : undefined;
        if (url) new Image().src = url;
        void fetchPhoto(id);
      }
      // Near the end of what's loaded: load the next page of the grid too.
      const index = items.current.findIndex((i) => i.id === photo.id);
      if (index >= items.current.length - 3 && loadMore.current) {
        void loadMore.current().then((list) => {
          items.current = list;
        });
      }
    },
    [fetchPhoto],
  );

  const show = useCallback(
    async (id: string) => {
      // Fetched alongside the photo's data, not after it.
      void loadPhotoView();
      setOpen((current) => ({
        id,
        photo: current?.id === id ? current.photo : cache.current.get(id),
      }));
      const photo = await fetchPhoto(id);
      setOpen((current) => (current?.id === id ? { id, photo, failed: !photo } : current));
      if (photo) {
        // No page load happens in the overlay: the view is reported from
        // here, for photos shown, never for neighbours loaded ahead.
        report(browserApi(), 'view', { album, secret, item: id });
        preload(photo);
      }
    },
    [album, secret, fetchPhoto, preload],
  );

  const openPhoto = useCallback(
    (item: Item) => {
      setBack(window.location.pathname + window.location.search);
      window.history.pushState({ [MARK]: item.id }, '', `${base}/${item.id}`);
      void show(item.id);
    },
    [base, show],
  );

  const move = useCallback(
    (id: string | null | undefined) => {
      if (!id) return;
      window.history.replaceState({ [MARK]: id }, '', `${base}/${id}`);
      void show(id);
    },
    [base, show],
  );

  const close = useCallback(() => {
    if (window.history.state?.[MARK]) window.history.back();
    else setOpen(null);
  }, []);

  // A photo moved to the trash: out of the grid, on to its neighbour. Every
  // loaded photo's position and neighbours changed, so none is kept.
  const trashed = useCallback(
    (photo: Photo) => {
      cache.current.clear();
      items.current = items.current.filter((i) => i.id !== photo.id);
      setRemoved((set) => new Set(set).add(photo.id));
      const neighbour = photo.next ?? photo.previous;
      if (neighbour) move(neighbour);
      else close();
    },
    [move, close],
  );

  // Back and Forward.
  useEffect(() => {
    const onPop = (event: PopStateEvent) => {
      const id = event.state?.[MARK] as string | undefined;
      if (id) void show(id);
      else setOpen(null);
    };
    window.addEventListener('popstate', onPop);
    return () => window.removeEventListener('popstate', onPop);
  }, [show]);

  // While open: the page behind doesn't scroll, focus stays inside, and it
  // returns to the photo's tile on closing.
  const openId = open?.id;
  const isOpen = open !== null;
  useEffect(() => {
    if (!isOpen) return;
    const root = document.documentElement;
    const previous = root.style.overflow;
    root.style.overflow = 'hidden';
    dialog.current?.focus();
    const trap = (event: KeyboardEvent) => {
      if (event.key !== 'Tab' || !dialog.current) return;
      const focusable = [
        ...dialog.current.querySelectorAll<HTMLElement>(
          'a[href], button:not([disabled]), [tabindex="0"]',
        ),
      ].filter((e) => e.offsetParent !== null);
      if (focusable.length === 0) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (
        event.shiftKey &&
        (document.activeElement === first || document.activeElement === dialog.current)
      ) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    // Whatever else takes focus (a scrollable panel is focusable too): if it
    // leaves the overlay, it comes back.
    const keep = (event: FocusEvent) => {
      const box = dialog.current;
      if (box && event.target instanceof Node && !box.contains(event.target)) box.focus();
    };
    document.addEventListener('keydown', trap);
    document.addEventListener('focusin', keep);
    return () => {
      document.removeEventListener('keydown', trap);
      document.removeEventListener('focusin', keep);
      root.style.overflow = previous;
    };
  }, [isOpen]);

  const lastOpen = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (openId) {
      lastOpen.current = openId;
      return;
    }
    const id = lastOpen.current;
    if (!id) return;
    lastOpen.current = undefined;
    const tile = document.querySelector<HTMLElement>(
      `.ls-photo-tile[data-item="${CSS.escape(id)}"]`,
    );
    if (tile) {
      const box = tile.getBoundingClientRect();
      if (box.bottom < 0 || box.top > window.innerHeight) tile.scrollIntoView({ block: 'center' });
      tile.focus({ preventScroll: true });
    }
  }, [openId]);

  const photo = open?.photo;
  return (
    <>
      <PhotoGrid
        {...props}
        removed={removed}
        onOpen={openPhoto}
        exposeLoader={(load) => {
          loadMore.current = async () => {
            const list = await load();
            items.current = list;
            return list;
          };
        }}
      />
      {open && (
        <div
          ref={dialog}
          className="ls-photo-overlay"
          role="dialog"
          aria-modal="true"
          aria-label={photo?.title || albumTitle}
          tabIndex={-1}
        >
          {photo ? (
            <Suspense
              fallback={
                <p className="ls-photo-loading ls-meta" role="status">
                  {t(lang, 'photo.loading')}
                </p>
              }
            >
              <PhotoView
                key={photo.id}
                photo={photo}
                albumTitle={albumTitle}
                album={album}
                secret={secret}
                lang={lang}
                links={{
                  close: back || base,
                  previous: photo.previous ? `${base}/${photo.previous}` : undefined,
                  next: photo.next ? `${base}/${photo.next}` : undefined,
                  self: `${base}/${photo.id}`,
                }}
                onClose={close}
                onPrevious={() => move(photo.previous)}
                onNext={() => move(photo.next)}
                canTrash={canTrash}
                onTrashed={() => trashed(photo)}
              />
            </Suspense>
          ) : (
            <p className="ls-photo-loading ls-meta" role="status">
              {open.failed ? t(lang, 'photo.failed') : t(lang, 'photo.loading')}
            </p>
          )}
        </div>
      )}
    </>
  );
}
