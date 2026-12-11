// One photo with its details: the photo large, a bar with close, position
// and actions, arrows to the neighbours, and the info panel. The same
// component renders the photo page on the server and the overlay over the
// album. Every control is a link or button that works without JavaScript;
// the overlay replaces the links' navigation with its own.
import { useEffect, useRef, useState, useSyncExternalStore } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { categoryName } from '../../lib/categories';
import { countTexts } from '../../lib/count';
import { copyrightLine, metadataRows } from '../../lib/photo';
import { LineIcon } from '../ui/LineIcon';
import { Picture } from '../ui/Picture';
import { DownloadMenu } from './DownloadMenu';
import { FullResolution } from './FullResolution';
import { ShareButton } from './ShareButton';
import { VideoPlayer } from './VideoPlayer';

export type Photo = components['schemas']['Photo'];

export interface PhotoLinks {
  close: string;
  previous?: string;
  next?: string;
  self: string;
}

interface Props {
  photo: Photo;
  albumTitle: string;
  links: PhotoLinks;
  lang: Language;
  /** Opened from a list across albums (search, a category, a tag): what
   * the bar shows instead of the album and the photo's place in it. */
  place?: { label: string; position: number; total: number };
  /** The album's short ID and unlisted secret, for downloads. */
  album: string;
  secret?: string;
  /** In the overlay: handlers instead of following the links. */
  onClose?: () => void;
  onPrevious?: () => void;
  onNext?: () => void;
  /** The signed-in user may change the album (its owner or an admin): offer
   * to move the photo to the trash. */
  canTrash?: boolean;
  /** In the overlay: called once the photo is in the trash, instead of
   * going on to its neighbour's page. */
  onTrashed?: () => void;
}

const SWIPE = 50;
/** Movement after which a one-finger touch is a swipe, not a tap. */
const CLAIM = 10;
const noSubscription = () => () => {};
/** Height of a video's own control bar, where swipes don't navigate. */
const CONTROLS = 72;

export function PhotoView({
  photo,
  albumTitle,
  links,
  place,
  lang,
  album,
  secret,
  onClose,
  onPrevious,
  onNext,
  canTrash = false,
  onTrashed,
}: Props) {
  const [details, setDetails] = useState(false);
  const [full, setFull] = useState(false);
  const [trashing, setTrashing] = useState(false);
  // Trashing needs the script: until it runs, the button isn't offered.
  const hydrated = useSyncExternalStore(
    noSubscription,
    () => true,
    () => false,
  );
  const megabytes = photo.full_resolution
    ? new Intl.NumberFormat(lang, { maximumFractionDigits: 1 }).format(
        photo.full_resolution.bytes / 1e6,
      )
    : '';
  const touch = useRef<{ x: number; y: number } | null>(null);
  const stage = useRef<HTMLDivElement>(null);
  const hdr = photo.image?.sources.some((s) => s.hdr) ?? false;
  const rows = metadataRows(photo, lang);
  const copyright = copyrightLine(photo.copyright);
  const counted = countTexts(photo.counts, lang);
  const ratio = photo.image ? photo.image.width / photo.image.height : 1.5;

  // Keyboard: arrows move, Escape closes. On the photo page the links do it.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey) return;
      const target = event.target as HTMLElement | null;
      // A focused video uses the arrow keys to seek.
      if (target?.closest('input, textarea, select, video')) return;
      const go = (handler: (() => void) | undefined, href: string | undefined) => {
        if (handler) handler();
        else if (href) window.location.assign(href);
        else return false;
        event.preventDefault();
        return true;
      };
      if (event.key === 'ArrowLeft') go(links.previous ? onPrevious : undefined, links.previous);
      else if (event.key === 'ArrowRight') go(links.next ? onNext : undefined, links.next);
      else if (event.key === 'Escape') go(onClose, links.close);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [links, onClose, onNext, onPrevious]);

  const follow = (handler: (() => void) | undefined) => (event: React.MouseEvent) => {
    if (!handler || event.metaKey || event.ctrlKey || event.shiftKey) return;
    event.preventDefault();
    handler();
  };

  // To the trash, not deleted for good: the owner can restore it from there.
  async function trash() {
    if (!window.confirm(t(lang, 'photo.trashConfirm'))) return;
    setTrashing(true);
    const { response } = await browserApi()
      .DELETE('/api/v1/media/{id}', {
        params: { path: { id: photo.id }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setTrashing(false);
    if (!response?.ok) {
      window.alert(t(lang, 'photo.trashFailed'));
      return;
    }
    if (onTrashed) onTrashed();
    // The photo's page is gone: replace it, so Back doesn't lead there.
    else window.location.replace(links.next ?? links.previous ?? links.close);
  }

  const trashButton = (className: string) =>
    canTrash &&
    hydrated && (
      <button
        type="button"
        className={`ls-button ${className} ls-button--icon ls-photo-trash`}
        aria-label={t(lang, 'photo.trash')}
        title={t(lang, 'photo.trash')}
        disabled={trashing}
        onClick={() => void trash()}
      >
        <LineIcon name="trash" />
      </button>
    );

  // Swipes: sideways to the neighbours, up and down for the details. Native,
  // non-passive listeners, because a swipe has to claim its touch: left to
  // the browser, iOS Safari pans the page instead and never reports an end.
  useEffect(() => {
    const element = stage.current;
    if (!element) return;
    const onStart = (event: TouchEvent) => {
      touch.current = null;
      // A second finger pinches; it's no swipe.
      if (event.touches.length !== 1) return;
      const t0 = event.touches[0];
      // A video's own controls sit along its bottom edge: dragging there seeks.
      const target = event.target;
      if (target instanceof HTMLVideoElement) {
        const rect = target.getBoundingClientRect();
        if (t0.clientY > rect.bottom - CONTROLS) return;
      }
      touch.current = { x: t0.clientX, y: t0.clientY };
    };
    const onMove = (event: TouchEvent) => {
      const start = touch.current;
      if (!start) return;
      if (event.touches.length !== 1) {
        touch.current = null;
        return;
      }
      const t0 = event.touches[0];
      // Past a tap's wobble the swipe is ours, so taps still click.
      const moved = Math.hypot(t0.clientX - start.x, t0.clientY - start.y);
      if (moved > CLAIM && event.cancelable) event.preventDefault();
    };
    const onEnd = (event: TouchEvent) => {
      const start = touch.current;
      touch.current = null;
      if (!start) return;
      const end = event.changedTouches[0];
      const dx = end.clientX - start.x;
      const dy = end.clientY - start.y;
      if (Math.abs(dx) > SWIPE && Math.abs(dx) > Math.abs(dy) * 1.5) {
        if (dx < 0 && links.next) (onNext ?? (() => window.location.assign(links.next!)))();
        if (dx > 0 && links.previous)
          (onPrevious ?? (() => window.location.assign(links.previous!)))();
      } else if (dy < -SWIPE && Math.abs(dy) > Math.abs(dx) * 1.5) {
        setDetails(true);
      } else if (dy > SWIPE && Math.abs(dy) > Math.abs(dx) * 1.5) {
        setDetails(false);
      }
    };
    const onCancel = () => {
      touch.current = null;
    };
    element.addEventListener('touchstart', onStart, { passive: true });
    element.addEventListener('touchmove', onMove, { passive: false });
    element.addEventListener('touchend', onEnd);
    element.addEventListener('touchcancel', onCancel);
    return () => {
      element.removeEventListener('touchstart', onStart);
      element.removeEventListener('touchmove', onMove);
      element.removeEventListener('touchend', onEnd);
      element.removeEventListener('touchcancel', onCancel);
    };
  }, [links, onNext, onPrevious]);

  return (
    <div className="ls-photo-view" data-details={details || undefined}>
      <div className="ls-photo-stage" ref={stage}>
        <div className="ls-photo-bar">
          <a
            className="ls-button ls-button--ghost ls-button--icon ls-photo-close"
            href={links.close}
            onClick={follow(onClose)}
            aria-label={t(lang, 'photo.close')}
          >
            <LineIcon name="close" />
          </a>
          <p className="ls-meta ls-photo-position">
            {place
              ? `${place.label} · ${place.position} / ${place.total}`
              : `${albumTitle} · ${photo.position} / ${photo.total}`}
          </p>
          <div className="ls-photo-tools">
            <ShareButton
              title={photo.title || albumTitle}
              url={links.self}
              label={t(lang, 'share.label')}
              copied={t(lang, 'share.copied')}
              className="ls-button ls-button--ghost ls-button--icon"
              count={{ album, secret, item: photo.id }}
            />
            <DownloadMenu
              lang={lang}
              album={album}
              secret={secret}
              photo={photo.id}
              offers={photo.downloads}
              className="ls-button ls-button--ghost ls-button--icon"
            />
            <button
              type="button"
              className="ls-button ls-button--ghost ls-button--icon ls-photo-info-toggle"
              aria-pressed={details}
              aria-label={t(lang, 'photo.info')}
              onClick={() => setDetails((d) => !d)}
            >
              <LineIcon name="info" />
            </button>
            {trashButton('ls-button--ghost')}
          </div>
        </div>

        <div className="ls-photo-frame" style={{ '--ar': ratio } as React.CSSProperties}>
          {photo.kind === 'video' ? (
            <VideoPlayer
              key={photo.id}
              lang={lang}
              stream={photo.video}
              image={photo.image}
              alt={photo.alt}
              durationMs={photo.duration_ms}
            />
          ) : (
            <Picture
              image={photo.image}
              alt={photo.alt}
              sizes="(max-width: 60rem) 100vw, calc(100vw - 20rem)"
              eager
              className="ls-photo-picture"
            />
          )}
        </div>

        {links.previous && (
          <a
            className="ls-button ls-button--icon ls-photo-arrow ls-photo-arrow--previous"
            href={links.previous}
            onClick={follow(onPrevious)}
            aria-label={t(lang, 'photo.previous')}
            rel="prev"
          >
            <LineIcon name="chevron-left" />
          </a>
        )}
        {links.next && (
          <a
            className="ls-button ls-button--icon ls-photo-arrow ls-photo-arrow--next"
            href={links.next}
            onClick={follow(onNext)}
            aria-label={t(lang, 'photo.next')}
            rel="next"
          >
            <LineIcon name="chevron-right" />
          </a>
        )}
      </div>

      <aside className="ls-photo-info" aria-label={t(lang, 'photo.details')}>
        <button
          type="button"
          className="ls-photo-handle"
          aria-expanded={details}
          aria-label={details ? t(lang, 'photo.hideDetails') : t(lang, 'photo.details')}
          onClick={() => setDetails((d) => !d)}
        />
        {hdr && <span className="ls-badge ls-badge--hdr">HDR</span>}
        {photo.title && <h1 className="ls-photo-title">{photo.title}</h1>}
        <div className="ls-photo-sheet-tools">
          <ShareButton
            title={photo.title || albumTitle}
            url={links.self}
            label={t(lang, 'share.label')}
            copied={t(lang, 'share.copied')}
            className="ls-button ls-button--secondary ls-button--icon"
            count={{ album, secret, item: photo.id }}
          />
          <DownloadMenu
            lang={lang}
            album={album}
            secret={secret}
            photo={photo.id}
            offers={photo.downloads}
            className="ls-button ls-button--secondary ls-button--icon"
          />
          <button
            type="button"
            className="ls-button ls-button--secondary"
            aria-expanded={details}
            onClick={() => setDetails((d) => !d)}
          >
            {details ? t(lang, 'photo.hideDetails') : t(lang, 'photo.info')}
          </button>
          {trashButton('ls-button--danger')}
        </div>
        <div className="ls-photo-more">
          {photo.description && <p className="ls-photo-description">{photo.description}</p>}
          {rows.length > 0 && (
            <dl className="ls-photo-meta">
              {rows.map((row) => (
                <div key={row.label}>
                  <dt>{row.label}</dt>
                  <dd>{row.value}</dd>
                </div>
              ))}
            </dl>
          )}
          {photo.category && (
            <p className="ls-photo-category">
              <a className="ls-chip" href={`/c/${photo.category.slug}`}>
                {categoryName(photo.category.names, lang)}
              </a>
            </p>
          )}
          {counted.length > 0 && <p className="ls-meta ls-photo-counts">{counted.join(' · ')}</p>}
          {photo.tags.length > 0 && (
            <ul className="ls-photo-tags ls-chips" aria-label={t(lang, 'photo.tags')}>
              {photo.tags.map((tag) => (
                <li key={tag.slug}>
                  <a className="ls-chip ls-chip--tag" href={`/t/${tag.slug}`}>
                    {tag.name}
                  </a>
                </li>
              ))}
            </ul>
          )}
        </div>
        {photo.full_resolution && (
          <button
            type="button"
            className="ls-button ls-button--secondary ls-photo-full"
            onClick={() => setFull(true)}
          >
            {t(lang, 'full.load', { size: `${megabytes} MB` })}
          </button>
        )}
        {copyright && <p className="ls-photo-copyright">{copyright}</p>}
        <a className="ls-photo-removal" href={`${links.self}/removal`}>
          {t(lang, 'photo.removal')}
        </a>
      </aside>
      {full && photo.full_resolution && (
        <FullResolution
          lang={lang}
          full={photo.full_resolution}
          alt={photo.alt}
          onClose={() => setFull(false)}
        />
      )}
    </div>
  );
}
