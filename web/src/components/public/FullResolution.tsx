// A photo in full resolution, over the photo view: zoom with the wheel,
// pinch or double-click, move by dragging. Loaded only when the visitor
// asks for it. Escape or the close button returns to the photo view.
import { useCallback, useEffect, useRef, useState } from 'react';

import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { fit, zoomAt, clamp, type View } from '../../lib/zoom';
import { LineIcon } from '../ui/LineIcon';

type Full = components['schemas']['FullImage'];

interface Props {
  lang: Language;
  full: Full;
  alt: string;
  onClose: () => void;
}

export function FullResolution({ lang, full, alt, onClose }: Props) {
  const frame = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<View>();
  const [loaded, setLoaded] = useState(false);
  const pointers = useRef(new Map<number, { x: number; y: number }>());
  const image = { width: full.width, height: full.height };

  const size = useCallback(() => {
    const box = frame.current?.getBoundingClientRect();
    return { width: box?.width ?? 1, height: box?.height ?? 1 };
  }, []);

  useEffect(() => {
    const reset = () => setView(fit({ width: full.width, height: full.height }, size()));
    reset();
    window.addEventListener('resize', reset);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('resize', reset);
      window.removeEventListener('keydown', onKey);
    };
  }, [full.width, full.height, onClose, size]);

  const local = (event: { clientX: number; clientY: number }) => {
    const box = frame.current!.getBoundingClientRect();
    return { x: event.clientX - box.left, y: event.clientY - box.top };
  };

  function onWheel(event: React.WheelEvent) {
    if (!view) return;
    // Trackpad pinches arrive as wheel events with ctrlKey: zoom faster.
    const factor = Math.exp(-event.deltaY * (event.ctrlKey ? 0.01 : 0.002));
    setView(zoomAt(view, factor, local(event), image, size()));
  }

  function onPointerDown(event: React.PointerEvent) {
    (event.target as Element).setPointerCapture?.(event.pointerId);
    pointers.current.set(event.pointerId, local(event));
  }

  function onPointerMove(event: React.PointerEvent) {
    const previous = pointers.current.get(event.pointerId);
    if (!previous || !view) return;
    const point = local(event);
    if (pointers.current.size === 2) {
      // Pinch: zoom by the change in distance, around the midpoint.
      const [other] = [...pointers.current].filter(([id]) => id !== event.pointerId);
      const o = other[1];
      const before = Math.hypot(previous.x - o.x, previous.y - o.y);
      const after = Math.hypot(point.x - o.x, point.y - o.y);
      if (before > 0) {
        const middle = { x: (point.x + o.x) / 2, y: (point.y + o.y) / 2 };
        setView(zoomAt(view, after / before, middle, image, size()));
      }
    } else {
      setView(
        clamp(
          { scale: view.scale, x: view.x + point.x - previous.x, y: view.y + point.y - previous.y },
          image,
          size(),
        ),
      );
    }
    pointers.current.set(event.pointerId, point);
  }

  function onPointerUp(event: React.PointerEvent) {
    pointers.current.delete(event.pointerId);
  }

  function onDoubleClick(event: React.MouseEvent) {
    if (!view) return;
    const fitted = fit(image, size());
    // Fitted: to one image pixel per screen pixel; otherwise back to fit.
    setView(
      view.scale > fitted.scale + 1e-6
        ? fitted
        : zoomAt(view, 1 / view.scale, local(event), image, size()),
    );
  }

  const hdr = full.sources.find((s) => s.hdr);
  const avif = full.sources.find((s) => s.format === 'avif' && !s.hdr);
  const jpeg = full.sources.find((s) => s.format === 'jpeg' && !s.hdr);

  return (
    <div className="ls-full" role="dialog" aria-modal="true" aria-label={t(lang, 'full.title')}>
      <button
        type="button"
        className="ls-button ls-button--ghost ls-button--icon ls-full-close"
        onClick={onClose}
        aria-label={t(lang, 'full.close')}
        autoFocus
      >
        <LineIcon name="close" />
      </button>
      {!loaded && <p className="ls-full-loading ls-meta">{t(lang, 'full.loading')}</p>}
      <div
        ref={frame}
        className="ls-full-frame"
        onWheel={onWheel}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onDoubleClick={onDoubleClick}
      >
        {view && (
          <picture>
            {hdr && <source srcSet={hdr.url} media="(dynamic-range: high)" type="image/jpeg" />}
            {avif && <source srcSet={avif.url} type="image/avif" />}
            <img
              src={jpeg?.url}
              alt={alt}
              width={full.width}
              height={full.height}
              draggable={false}
              onLoad={() => setLoaded(true)}
              style={{
                transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})`,
              }}
            />
          </picture>
        )}
      </div>
    </div>
  );
}
