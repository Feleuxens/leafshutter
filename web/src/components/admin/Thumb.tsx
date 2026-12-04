// A small photo for admin lists, cropped to its frame.
import type { Image } from '../../lib/images';
import { Picture } from '../ui/Picture';

interface Props {
  image: Image | null | undefined;
  sizes: string;
  className?: string;
  alt?: string;
}

export function Thumb({ image, sizes, className = 'ls-thumb', alt = '' }: Props) {
  return <Picture image={image} sizes={sizes} alt={alt} className={className} framed />;
}
