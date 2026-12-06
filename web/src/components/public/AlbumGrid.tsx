// The overview's album grid with endless scrolling. The first pages are
// rendered on the server; more load when the end comes into view. The number
// of loaded pages goes into the address (?page=N), so Back returns to the
// same place. Without JavaScript, a link loads the next page.
import { useEffect, useRef, useState } from 'react';

import type { Album } from '../../admin/albums';
import { browserApi } from '../../api/browser';
import { t, type Language } from '../../i18n/public';
import { albumMeta } from '../../lib/format';
import { albumUrl } from '../../site';
import { AlbumTile } from './AlbumTile';

interface Props {
  albums: Album[];
  /** Albums already shown above the grid (the banner). */
  skip: number;
  pageSize: number;
  pages: number;
  hasMore: boolean;
  lang: Language;
  titles?: 'over' | 'below';
  /** Endless scrolling; with page numbers, the page shows a pager instead. */
  endless?: boolean;
  /** The category filter: only albums with photos of it (its slug). */
  category?: string;
  /** Most viewed first, over the last 30 days or all time. */
  sort?: 'views_30d' | 'views_all';
}

const SIZES = '(max-width: 40rem) 50vw, (max-width: 64rem) 33vw, 20vw';

export function AlbumGrid({
  albums: initial,
  skip,
  pageSize,
  pages: initialPages,
  hasMore: initialMore,
  lang,
  titles = 'over',
  endless = true,
  category,
  sort,
}: Props) {
  const [albums, setAlbums] = useState(initial);
  const [pages, setPages] = useState(initialPages);
  const [hasMore, setHasMore] = useState(initialMore);
  const [loading, setLoading] = useState(false);
  const [failed, setFailed] = useState(false);
  const sentinel = useRef<HTMLAnchorElement>(null);

  useEffect(() => {
    const target = sentinel.current;
    if (!target || !endless || !hasMore || loading || failed) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) void loadMore();
      },
      { rootMargin: '800px 0px' },
    );
    observer.observe(target);
    return () => observer.disconnect();
  });

  async function loadMore() {
    if (loading) return;
    setLoading(true);
    const offset = skip + albums.length;
    const { data } = await browserApi()
      .GET('/api/v1/albums', {
        params: { query: { offset, limit: pageSize + 1, category, sort } },
      })
      .catch(() => ({ data: undefined }));
    if (!data) {
      setFailed(true);
      setLoading(false);
      return;
    }
    const next = pages + 1;
    setAlbums((list) => [...list, ...data.slice(0, pageSize)]);
    setHasMore(data.length > pageSize);
    setPages(next);
    setLoading(false);
    const url = new URL(window.location.href);
    url.searchParams.set('page', String(next));
    window.history.replaceState(window.history.state, '', url);
  }

  return (
    <>
      <ul className="ls-album-grid" role="list">
        {albums.map((album, i) => (
          <li key={album.id}>
            <AlbumTile
              album={album}
              href={albumUrl(album.slug)}
              meta={albumMeta(album, lang, false).join(' · ')}
              sizes={SIZES}
              eager={i < 5}
              titles={titles}
            />
          </li>
        ))}
      </ul>
      {endless && hasMore && (
        <p className="ls-load-more" aria-live="polite">
          <a
            ref={sentinel}
            className="ls-meta"
            href={`?page=${pages + 1}`}
            onClick={(e) => {
              e.preventDefault();
              setFailed(false);
              void loadMore();
            }}
          >
            {loading ? t(lang, 'overview.loading') : t(lang, 'overview.more')}
          </a>
        </p>
      )}
    </>
  );
}
