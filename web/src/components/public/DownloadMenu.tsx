// The download button: a menu of what the album allows, labelled by what
// the visitor gets ("Original (HEIC, 24 MP)", "Web size (2560 px)"). Files
// are made on the first request; the button waits for them, then the
// browser downloads the file. Each request waits up to a few seconds on the
// server, so the button asks again right away while a file isn't ready. A file that can't be made (the server says
// `failed`) shows a message at once instead of waiting.
import { useEffect, useRef, useState } from 'react';

import { browserApi } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { LineIcon } from '../ui/LineIcon';

type Offer = components['schemas']['Offer'];

interface Props {
  lang: Language;
  album: string;
  secret?: string;
  photo: string;
  offers: Offer[];
  className: string;
  /** Show a text label next to the icon. */
  labelled?: boolean;
}

/** Requests before giving up: each waits up to 4 s on the server. */
const ATTEMPTS = 45;

/** "24 MP" for photos, "3840 × 2160" for videos. */
function size(offer: Offer): string {
  if (!offer.width || !offer.height) return '';
  if (offer.format === 'mp4' || offer.format === 'mov') return `${offer.width} × ${offer.height}`;
  const mp = (offer.width * offer.height) / 1e6;
  return `${mp >= 10 ? Math.round(mp) : mp.toFixed(1)} MP`;
}

export function offerLabel(lang: Language, offer: Offer): string {
  const format = offer.format === 'heif' ? 'HEIC' : offer.format.toUpperCase();
  switch (offer.kind) {
    case 'original':
      return t(lang, 'download.original', { format, size: size(offer) });
    case 'jpeg':
      return t(lang, 'download.jpeg', { size: size(offer) });
    default:
      return offer.format === 'mp4'
        ? t(lang, 'download.webVideo', {
            size: `${Math.min(offer.width ?? 0, offer.height ?? 0)}p`,
          })
        : t(lang, 'download.web', {
            size: `${Math.max(offer.width ?? 0, offer.height ?? 0)} px`,
          });
  }
}

export function DownloadMenu({ lang, album, secret, photo, offers, className, labelled }: Props) {
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState<string>();
  /** `failed`: no answer in time, try again. `unavailable`: it can't be made. */
  const [error, setError] = useState<'failed' | 'unavailable'>();
  const menu = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const close = (event: MouseEvent | KeyboardEvent) => {
      if (event instanceof KeyboardEvent && event.key !== 'Escape') return;
      if (event instanceof MouseEvent && menu.current?.contains(event.target as Node)) return;
      setOpen(false);
    };
    document.addEventListener('click', close);
    document.addEventListener('keydown', close);
    return () => {
      document.removeEventListener('click', close);
      document.removeEventListener('keydown', close);
    };
  }, [open]);

  if (offers.length === 0) return null;

  async function download(offer: Offer) {
    setBusy(offer.kind);
    setError(undefined);
    for (let i = 0; i < ATTEMPTS; i += 1) {
      const { data } = await browserApi()
        .GET('/api/v1/albums/{id}/media/{item}/downloads/{kind}', {
          params: { path: { id: album, item: photo, kind: offer.kind }, query: { secret } },
        })
        .catch(() => ({ data: undefined }));
      if (!data) break;
      if (data.ready && data.url) {
        setBusy(undefined);
        setOpen(false);
        window.location.assign(data.url);
        return;
      }
      if (data.failed) {
        setBusy(undefined);
        setError('unavailable');
        return;
      }
    }
    setBusy(undefined);
    setError('failed');
  }

  return (
    <div className="ls-download" ref={menu}>
      <button
        type="button"
        className={className}
        aria-haspopup="menu"
        aria-expanded={open}
        aria-label={t(lang, 'download.label')}
        title={t(lang, 'download.label')}
        onClick={() => setOpen((o) => !o)}
      >
        <LineIcon name="download" />
        {labelled && <span>{t(lang, 'download.label')}</span>}
      </button>
      {open && (
        <div className="ls-download-menu" role="menu">
          {offers.map((offer) => (
            <button
              key={offer.kind}
              type="button"
              role="menuitem"
              className="ls-download-option"
              disabled={busy !== undefined}
              onClick={() => void download(offer)}
            >
              {offerLabel(lang, offer)}
              {busy === offer.kind && (
                <span className="ls-meta"> · {t(lang, 'download.preparing')}</span>
              )}
            </button>
          ))}
          {error && (
            <p className="ls-download-error" role="alert">
              {t(lang, error === 'failed' ? 'download.failed' : 'download.unavailable')}
            </p>
          )}
        </div>
      )}
    </div>
  );
}
