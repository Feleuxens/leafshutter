// The album's photos. The photo view over the album comes with #62; until
// then, photos open their own page.
import type { Language } from '../../i18n';
import { PhotoGrid, type Item } from './PhotoGrid';

interface Props {
  album: string;
  albumTitle: string;
  secret?: string;
  items: Item[];
  pageSize: number;
  pages: number;
  hasMore: boolean;
  total: number;
  base: string;
  lang: Language;
}

export function AlbumViewer(props: Props) {
  return <PhotoGrid {...props} />;
}
