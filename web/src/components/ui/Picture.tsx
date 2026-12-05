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
}

export function Picture({ image, sizes, alt, eager = false, className }: Props) {
  const p = image ? picture(image) : undefined;
  const placeholder = placeholderUrl(image);
  return (
    <span
      className={className ? `ls-picture ${className}` : 'ls-picture'}
      style={
        {
          ...(placeholder ? { backgroundImage: `url(${placeholder})` } : {}),
          // The photo's shape; frames that crop set their own aspect-ratio.
          ...(p ? { '--ls-ratio': `${p.width} / ${p.height}` } : {}),
        } as React.CSSProperties
      }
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
