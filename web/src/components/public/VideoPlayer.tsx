// A video in the photo view. Until the visitor presses play it is only its
// poster: no video data, and no hls.js, loads before that. Safari (and every
// browser that plays HLS itself) gets the stream natively; the others get it
// through hls.js, loaded on demand. The quality menu offers Auto and every
// rendition; natively, a fixed quality plays that rendition's playlist.
// Videos with HDR renditions (#51) play in HDR where the display shows HDR
// and the browser plays HEVC; everywhere else the H.264 SDR renditions.
// When playing fails because the bot check's cookie is missing or ran out,
// the player solves the check in the background and starts again where it
// was, once.
import { useEffect, useRef, useState } from 'react';

import type { components } from '../../api/schema';
import { t, type Language } from '../../i18n/public';
import { formatDuration } from '../../lib/format';
import { HDR_CODECS, hdrDisplay, label, menuVariants, variants, type Variant } from '../../lib/hls';
import { headStatus, recoverable } from '../../lib/recover';
import { solveCheckOnce } from '../../lib/solve';
import type { Image } from '../../lib/images';
import { LineIcon } from '../ui/LineIcon';
import { Picture } from '../ui/Picture';

type Stream = components['schemas']['VideoStream'];

interface Props {
  lang: Language;
  stream: Stream | null | undefined;
  image: Image | null | undefined;
  alt: string;
  durationMs: number | null | undefined;
}

const HLS_TYPE = 'application/vnd.apple.mpegurl';

/** A JPEG of the poster for the video element, about screen-sized. */
function posterUrl(image: Image | null | undefined): string | undefined {
  const jpegs = (image?.sources ?? [])
    .filter((s) => s.format === 'jpeg' && !s.hdr)
    .sort((a, b) => a.width - b.width);
  return (jpegs.find((s) => s.width >= 1600) ?? jpegs.at(-1))?.url;
}

interface Engine {
  /** Plays a variant, or chooses by itself for `undefined`. */
  choose(variant: Variant | undefined): void;
  destroy(): void;
}

export function VideoPlayer({ lang, stream, image, alt, durationMs }: Props) {
  const [started, setStarted] = useState(false);
  const [list, setList] = useState<Variant[]>([]);
  const [quality, setQuality] = useState('auto');
  const [failed, setFailed] = useState(false);
  /** Increases to attach the stream again after the bot check. */
  const [attempt, setAttempt] = useState(0);
  const video = useRef<HTMLVideoElement>(null);
  const engine = useRef<Engine | null>(null);
  const retried = useRef(false);
  const failure = useRef<(() => void) | undefined>(undefined);
  const resumeAt = useRef(0);

  useEffect(() => {
    const element = video.current;
    if (!started || !stream || !element) return;
    let cancelled = false;
    const master = new URL(stream.playlist, window.location.href).href;
    // HDR needs a display that shows it and a browser that plays HEVC.
    const plays = (type: string) =>
      element.canPlayType(HLS_TYPE)
        ? element.canPlayType(type) !== ''
        : typeof MediaSource !== 'undefined' && MediaSource.isTypeSupported(type);
    const hdr = stream.hdr && hdrDisplay() && plays(HDR_CODECS);

    // A failure: if the bot check is the reason, solve it and attach again
    // at the same moment; otherwise, or the second time, show the message.
    const fail = () => {
      if (cancelled) return;
      if (retried.current) {
        setFailed(true);
        return;
      }
      retried.current = true;
      resumeAt.current = element.currentTime;
      void recoverable(master, { status: headStatus, solve: solveCheckOnce }).then((ok) => {
        if (cancelled) return;
        if (ok) setAttempt((n) => n + 1);
        else setFailed(true);
      });
    };
    failure.current = fail;

    fetch(master, { credentials: 'same-origin' })
      .then((r) => (r.ok ? r.text() : ''))
      .then((text) => {
        if (!cancelled) setList(menuVariants(variants(text, master), hdr));
      })
      .catch(() => undefined);

    async function attach(element: HTMLVideoElement) {
      if (element.canPlayType(HLS_TYPE)) {
        element.src = master;
        engine.current = nativeEngine(element, master);
      } else {
        const { default: Hls } = await import('hls.js/light');
        if (cancelled) return;
        if (!Hls.isSupported()) {
          setFailed(true);
          return;
        }
        // Auto never picks a rendition larger than the player shows, and
        // HDR renditions only where the display shows HDR.
        const hls = new Hls({
          capLevelToPlayerSize: true,
          videoPreference: hdr ? { preferHDR: true } : { allowedVideoRanges: ['SDR'] },
        });
        hls.on(Hls.Events.ERROR, (_event, data) => {
          if (data.fatal) fail();
        });
        hls.loadSource(master);
        hls.attachMedia(element);
        engine.current = {
          choose(variant) {
            const index = variant
              ? hls.levels.findIndex((level) =>
                  level.url.some((u) => u.endsWith(`/${variant.name}/index.m3u8`)),
                )
              : -1;
            hls.currentLevel = index;
          },
          destroy: () => hls.destroy(),
        };
      }
      if (resumeAt.current > 0) {
        const at = resumeAt.current;
        element.addEventListener('loadedmetadata', () => (element.currentTime = at), {
          once: true,
        });
      }
      element.focus();
      element.play().catch(() => undefined);
    }
    void attach(element);

    return () => {
      cancelled = true;
      failure.current = undefined;
      engine.current?.destroy();
      engine.current = null;
      element.pause();
      element.removeAttribute('src');
      element.load();
    };
  }, [started, stream, attempt]);

  if (!stream) {
    return (
      <div className="ls-video">
        <Picture image={image} alt={alt} sizes="100vw" eager className="ls-photo-picture" />
        <p className="ls-video-note">{t(lang, 'video.pending')}</p>
      </div>
    );
  }

  if (!started) {
    const length = durationMs == null ? '' : formatDuration(durationMs / 1000);
    return (
      <div className="ls-video">
        <Picture
          image={image}
          alt={alt}
          sizes="(max-width: 60rem) 100vw, calc(100vw - 20rem)"
          eager
          className="ls-photo-picture"
        />
        <button
          type="button"
          className="ls-video-play"
          aria-label={t(lang, 'video.play', { duration: length })}
          onClick={() => setStarted(true)}
        >
          <LineIcon name="play" />
          {length && <span aria-hidden="true">{length}</span>}
        </button>
      </div>
    );
  }

  return (
    <div className="ls-video">
      <video
        ref={video}
        className="ls-video-element"
        controls
        playsInline
        preload="auto"
        poster={posterUrl(image)}
        aria-label={alt || t(lang, 'video.label')}
        onError={(event) => {
          // Taking the stream away (when attaching again) is no failure.
          if (!event.currentTarget.hasAttribute('src')) return;
          if (failure.current) failure.current();
          else setFailed(true);
        }}
      />
      {list.length > 1 && (
        <label className="ls-video-quality">
          <span className="ls-visually-hidden">{t(lang, 'video.quality')}</span>
          <select
            value={quality}
            onChange={(event) => {
              const value = event.target.value;
              setQuality(value);
              engine.current?.choose(list.find((v) => v.name === value));
            }}
          >
            <option value="auto">{t(lang, 'video.auto')}</option>
            {list.map((v) => (
              <option key={v.name} value={v.name}>
                {label(v)}
              </option>
            ))}
          </select>
        </label>
      )}
      {failed && <p className="ls-video-note">{t(lang, 'video.failed')}</p>}
    </div>
  );
}

/** Native HLS: a fixed quality plays that rendition's playlist, at the same
 * moment and in the same state. */
function nativeEngine(element: HTMLVideoElement, master: string): Engine {
  return {
    choose(variant) {
      const at = element.currentTime;
      const playing = !element.paused;
      element.src = variant?.url ?? master;
      element.addEventListener(
        'loadedmetadata',
        () => {
          element.currentTime = at;
          if (playing) element.play().catch(() => undefined);
        },
        { once: true },
      );
    },
    destroy() {},
  };
}
