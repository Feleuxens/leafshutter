// A category's photos from public albums, newest first, in the masonry grid.
// Each photo links to its page in its album; more load while scrolling.
import { useEffect, useMemo, useRef, useState } from 'react';

import { browserApi } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { masonryStyle, MASONRY_COLUMNS, placeMasonry } from '../../lib/masonry';
import { Picture } from '../ui/Picture';
import { VideoBadge } from '../ui/VideoBadge';

type Item = components['schemas']['CategoryItem'];

interface Props {
  category: string;
  items: Item[];
  pageSize: number;
  hasMore: boolean;
  total: number;
  lang: Language;
}

/** How wide a masonry column is shown, matching the column counts in public.css. */
const SIZES = '(max-width: 40rem) 50vw, (max-width: 64rem) 34vw, 26vw';

export function CategoryGrid({
  category,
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
        const { data } = await browserApi()
          .GET('/api/v1/categories/{slug}/media', {
            params: {
              path: { slug: category },
              query: { offset: items.length, limit: pageSize + 1 },
            },
          })
          .catch(() => ({ data: undefined }));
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
  }, [category, hasMore, items.length, pageSize]);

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
