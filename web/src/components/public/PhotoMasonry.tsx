// Photos across albums in the masonry grid: a category's or a tag's photos
// from public albums, or search results. Each photo links to its page in its
// album; more load while scrolling.
import { useEffect, useMemo, useRef, useState } from 'react';

import { browserApi } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { masonryStyle, MASONRY_COLUMNS, placeMasonry } from '../../lib/masonry';
import { Picture } from '../ui/Picture';
import { VideoBadge } from '../ui/VideoBadge';

type Item = components['schemas']['CategoryItem'] | components['schemas']['ListedPhoto'];

/** Where more photos come from. */
export type Source =
  | { kind: 'category'; slug: string }
  | { kind: 'tag'; slug: string }
  | { kind: 'search'; q: string };

/** The next page of photos from `source`, one more than asked to see if
 * there are more. */
async function load(source: Source, offset: number, limit: number): Promise<Item[] | undefined> {
  const api = browserApi();
  const query = { offset, limit };
  const request =
    source.kind === 'category'
      ? api.GET('/api/v1/categories/{slug}/media', {
          params: { path: { slug: source.slug }, query },
        })
      : source.kind === 'tag'
        ? api.GET('/api/v1/tags/{slug}/media', { params: { path: { slug: source.slug }, query } })
        : api
            .GET('/api/v1/search', { params: { query: { q: source.q, ...query } } })
            .then((r) => ({ data: r.data?.photos }));
  const { data } = await request.catch(() => ({ data: undefined }));
  return data;
}

interface Props {
  source: Source;
  items: Item[];
  pageSize: number;
  hasMore: boolean;
  total: number;
  lang: Language;
}

/** How wide a masonry column is shown, matching the column counts in public.css. */
const SIZES = '(max-width: 40rem) 50vw, (max-width: 64rem) 34vw, 26vw';

export function PhotoMasonry({
  source,
  items: initial,
  pageSize,
  hasMore: initialMore,
  total,
  lang,
}: Props) {
  const [items, setItems] = useState(initial);
  const [hasMore, setHasMore] = useState(initialMore);
  const [loading, setLoading] = useState(false);
  const sentinel = useRef<HTMLDivElement>(null);
  const busy = useRef(false);

  useEffect(() => {
    const target = sentinel.current;
    if (!target || !hasMore) return;
    const observer = new IntersectionObserver(
      async (entries) => {
        if (!entries.some((e) => e.isIntersecting) || busy.current) return;
        busy.current = true;
        setLoading(true);
        const data = await load(source, items.length, pageSize + 1);
        if (data) {
          setItems((list) => [...list, ...data.slice(0, pageSize)]);
          setHasMore(data.length > pageSize);
        }
        setLoading(false);
        busy.current = false;
      },
      { rootMargin: '800px 0px' },
    );
    observer.observe(target);
    return () => observer.disconnect();
  }, [source, hasMore, items.length, pageSize]);

  const ratios = items.map((item) => (item.image ? item.image.width / item.image.height : 1));
  const key = ratios.join(',');
  const placements = useMemo(
    () => MASONRY_COLUMNS.map((columns) => placeMasonry(ratios, columns)),
    // The placement depends only on the ratios, in order.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [key],
  );

  return (
    <>
      {/* Masonry rows are sized by the grid's own width: a query container. */}
      <div className="ls-photo-masonry">
        <ul className="ls-photo-grid" data-layout="masonry" role="list">
          {items.map((item, index) => {
            const hdr = item.image?.sources.some((s) => s.hdr) ?? false;
            const style = { '--ar': ratios[index], ...masonryStyle(placements, index) };
            return (
              <li key={item.id} style={style as React.CSSProperties}>
                <a className="ls-photo-tile" href={`/a/${item.album}/${item.id}`}>
                  <Picture image={item.image} sizes={SIZES} alt={item.title} eager={index < 6} />
                  {hdr && <span className="ls-badge ls-badge--hdr ls-badge--on-photo">HDR</span>}
                  {item.kind === 'video' && (
                    <VideoBadge lang={lang} durationMs={item.duration_ms} onPhoto />
                  )}
                </a>
              </li>
            );
          })}
        </ul>
      </div>
      {hasMore && (
        <div ref={sentinel} className="ls-load-more ls-meta" aria-live="polite">
          {loading
            ? t(lang, 'album.loading')
            : t(lang, 'album.progress', { shown: String(items.length), total: String(total) })}
        </div>
      )}
    </>
  );
}
