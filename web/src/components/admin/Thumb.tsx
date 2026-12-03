// A small photo for lists, with its blurred placeholder underneath.
import { picture, placeholderUrl, type Image } from '../../lib/images';

interface Props {
  image: Image | null | undefined;
  sizes: string;
  className?: string;
  alt?: string;
}

export function Thumb({ image, sizes, className = 'ls-thumb', alt = '' }: Props) {
  const p = image ? picture(image) : undefined;
  const placeholder = placeholderUrl(image);
  return (
    <span
      className={className}
      style={placeholder ? { backgroundImage: `url(${placeholder})` } : undefined}
    >
      {p && (
        <picture>
          {p.sources.map((s) => (
            <source key={s.type} type={s.type} srcSet={s.srcset} sizes={sizes} />
          ))}
          <img
            src={p.src}
            srcSet={p.srcset}
            sizes={sizes}
            width={p.width}
            height={p.height}
            alt={alt}
            loading="lazy"
            decoding="async"
          />
        </picture>
      )}
    </span>
  );
}
