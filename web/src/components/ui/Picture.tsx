// A photo for any page: AVIF/WebP/JPEG in every size, HDR versions for HDR
// displays, width and height so nothing jumps, and the blurred placeholder
// underneath until the photo arrives. Rendered on the server; works in
// islands too.
import { picture, placeholderUrl, type Image } from '../../lib/images';

interface Props {
  image: Image | null | undefined;
  /** The `sizes` attribute: how wide the photo is shown, per layout. */
  sizes: string;
  alt: string;
  /** Above the fold: load right away and with high priority. */
  eager?: boolean;
  className?: string;
  /** The frame's shape comes from CSS (a crop, as in admin thumbnails),
   * not from the photo. */
  framed?: boolean;
}

export function Picture({ image, sizes, alt, eager = false, className, framed = false }: Props) {
  const p = image ? picture(image) : undefined;
  const placeholder = placeholderUrl(image);
  return (
    <span
      className={className ? `ls-picture ${className}` : 'ls-picture'}
      style={{
        ...(placeholder ? { backgroundImage: `url(${placeholder})` } : {}),
        ...(p && !framed ? { aspectRatio: `${p.width} / ${p.height}` } : {}),
      }}
    >
      {p && (
        <picture>
          {p.sources.map((s) => (
            <source
              key={`${s.media ?? ''}${s.type}`}
              type={s.type}
              srcSet={s.srcset}
              sizes={sizes}
              media={s.media}
            />
          ))}
          <img
            src={p.src}
            srcSet={p.srcset}
            sizes={sizes}
            width={p.width}
            height={p.height}
            alt={alt}
            loading={eager ? 'eager' : 'lazy'}
            fetchPriority={eager ? 'high' : undefined}
            decoding="async"
          />
        </picture>
      )}
    </span>
  );
}
