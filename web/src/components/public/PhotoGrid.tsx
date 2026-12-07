// An album's photos in justified rows (each photo keeps its shape, rows fill
// the width, and the order stays left to right) or in masonry columns (see
// lib/masonry.ts), as the site's layout says. Width and height are known
// before loading, so nothing moves while photos arrive or more are added.
// More photos load when the end comes into view; without JavaScript, a link
// loads the next page.
import { useEffect, useMemo, useRef, useState } from 'react';

import { browserApi } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { masonryStyle, MASONRY_COLUMNS, placeMasonry } from '../../lib/masonry';
import { Picture } from '../ui/Picture';
import { VideoBadge } from '../ui/VideoBadge';

export type Item = components['schemas']['AlbumItem'];

interface Props {
  album: string;
  secret?: string;
  items: Item[];
  pageSize: number;
  pages: number;
  hasMore: boolean;
  total: number;
  /** The photo page URL for an item. */
  base: string;
  lang: Language;
  /** Called instead of following the link, to open the photo over the album. */
  onOpen?: (item: Item, index: number, items: Item[]) => void;
  /** Lets the photo view load more photos while browsing. */
  exposeLoader?: (load: () => Promise<Item[]>) => void;
  /** Endless scrolling; with page numbers, the page shows a pager instead. */
  endless?: boolean;
  /** Masonry columns instead of justified rows. */
  masonry?: boolean;
  /** Items moved to the trash from the photo view: taken out of the grid. */
  removed?: ReadonlySet<string>;
}

/** Row heights in CSS pixels, matching `--row` in public.css. */
const ROW_PHONE = 100;
const ROW_WIDE = 280;

/** How wide a masonry column is shown, matching the column counts in public.css. */
const MASONRY_SIZES = '(max-width: 40rem) 50vw, (max-width: 64rem) 34vw, 26vw';

function sizesFor(ratio: number): string {
  // Rows stretch photos by up to about a quarter to fill the width.
  return `(max-width: 40rem) ${Math.round(ROW_PHONE * ratio * 1.25)}px, ${Math.round(ROW_WIDE * ratio * 1.25)}px`;
}

export function PhotoGrid({
  album,
  secret,
  items: initial,
  pageSize,
  pages: initialPages,
  hasMore: initialMore,
  total,
  base,
  lang,
  onOpen,
  exposeLoader,
  endless = true,
  masonry = false,
  removed,
}: Props) {
  const [items, setItems] = useState(initial);
  const [pages, setPages] = useState(initialPages);
  const [hasMore, setHasMore] = useState(initialMore);
  const [loading, setLoading] = useState(false);
  const sentinel = useRef<HTMLAnchorElement>(null);
  // The latest values for loadMore, which the photo view calls later.
  const state = useRef({ items, hasMore, loading, pages });
  useEffect(() => {
    state.current = { items, hasMore, loading, pages };
  }, [items, hasMore, loading, pages]);

  async function loadMore(): Promise<Item[]> {
    const current = state.current;
    if (!endless || current.loading || !current.hasMore) return current.items;
    setLoading(true);
    state.current.loading = true;
    const { data } = await browserApi()
      .GET('/api/v1/albums/{id}/media', {
        params: {
          path: { id: album },
          query: { secret, offset: current.items.length, limit: pageSize + 1 },
        },
      })
      .catch(() => ({ data: undefined }));
    setLoading(false);
    state.current.loading = false;
    if (!data) return current.items;
    const next = [...current.items, ...data.slice(0, pageSize)];
    state.current.items = next;
    setItems(next);
    setHasMore(data.length > pageSize);
    setPages(current.pages + 1);
    const url = new URL(window.location.href);
    if (!url.pathname.endsWith(album)) {
      url.searchParams.set('page', String(current.pages + 1));
      window.history.replaceState(window.history.state, '', url);
    }
    return next;
  }

  // Trashed items leave the list, so the next page starts where it should.
  useEffect(() => {
    if (!removed?.size) return;
    const kept = state.current.items.filter((i) => !removed.has(i.id));
    if (kept.length === state.current.items.length) return;
    state.current.items = kept;
    setItems(kept);
  }, [removed]);

  useEffect(() => {
    exposeLoader?.(loadMore);
  });

  useEffect(() => {
    const target = sentinel.current;
    if (!target || !endless || !hasMore || loading) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) void loadMore();
      },
      { rootMargin: '1200px 0px' },
    );
    observer.observe(target);
    return () => observer.disconnect();
  });

  const ratios = items.map((item) => (item.image ? item.image.width / item.image.height : 1));
  const key = ratios.join(',');
  const placements = useMemo(
    () => (masonry ? MASONRY_COLUMNS.map((columns) => placeMasonry(ratios, columns)) : []),
    // The placement depends only on the ratios, in order.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [masonry, key],
  );

  const grid = (
    <ul className="ls-photo-grid" data-layout={masonry ? 'masonry' : undefined} role="list">
      {items.map((item, index) => {
        const ratio = ratios[index];
        const hdr = item.image?.sources.some((s) => s.hdr) ?? false;
        const style = masonry
          ? { '--ar': ratio, ...masonryStyle(placements, index) }
          : { '--ar': ratio };
        return (
          <li key={item.id} style={style as React.CSSProperties}>
            <a
              className="ls-photo-tile"
              id={item.id}
              href={`${base}/${item.id}`}
              data-item={item.id}
              onClick={(event) => {
                if (
                  !onOpen ||
                  event.metaKey ||
                  event.ctrlKey ||
                  event.shiftKey ||
                  event.button !== 0
                )
                  return;
                event.preventDefault();
                onOpen(item, index, items);
              }}
            >
              <Picture
                image={item.image}
                sizes={masonry ? MASONRY_SIZES : sizesFor(ratio)}
                alt={item.title}
                eager={index < 6}
              />
              {hdr && <span className="ls-badge ls-badge--hdr ls-badge--on-photo">HDR</span>}
              {item.kind === 'video' && (
                <VideoBadge lang={lang} durationMs={item.duration_ms} onPhoto />
              )}
            </a>
          </li>
        );
      })}
    </ul>
  );

  return (
    <>
      {/* Masonry rows are sized by the grid's own width: a query container. */}
      {masonry ? <div className="ls-photo-masonry">{grid}</div> : grid}
      {endless && hasMore && (
        <p className="ls-load-more" aria-live="polite">
          <a
            ref={sentinel}
            className="ls-meta"
            href={`?page=${pages + 1}`}
            onClick={(e) => {
              e.preventDefault();
              void loadMore();
            }}
          >
            {t(lang, 'album.progress', {
              shown: String(items.length),
              total: String(Math.max(total - (removed?.size ?? 0), items.length)),
            })}
            {' · '}
            {loading ? t(lang, 'album.loading') : t(lang, 'album.more')}
          </a>
        </p>
      )}
    </>
  );
}
