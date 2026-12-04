// A square album tile: cover with title and metadata line over it.
import type { Album } from '../../admin/albums';
import { Picture } from '../ui/Picture';

interface Props {
  album: Album;
  href: string;
  meta: string;
  sizes: string;
  eager?: boolean;
  /** Title and metadata over the photo (Darkroom) or below it. */
  titles?: 'over' | 'below';
}

export function AlbumTile({ album, href, meta, sizes, eager, titles = 'over' }: Props) {
  if (titles === 'below') {
    return (
      <a className="ls-album-tile ls-album-tile--below" href={href}>
        <Picture
          image={album.cover_image}
          sizes={sizes}
          alt=""
          eager={eager}
          className="ls-album-tile-cover"
        />
        <span className="ls-album-tile-text">
          <span className="ls-album-tile-title">{album.title}</span>
          {meta && <span className="ls-meta">{meta}</span>}
        </span>
      </a>
    );
  }
  return (
    <a className="ls-album-tile" href={href}>
      <Picture
        image={album.cover_image}
        sizes={sizes}
        alt=""
        eager={eager}
        className="ls-album-tile-cover"
      />
      <span className="ls-on-photo ls-album-tile-text">
        <span className="ls-album-tile-title">{album.title}</span>
        {meta && <span className="ls-meta ls-meta--on-photo">{meta}</span>}
      </span>
    </a>
  );
}
