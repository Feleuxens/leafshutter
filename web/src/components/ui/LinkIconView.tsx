// The same link icons as LinkIcon.astro, for React islands. Decorative.
import { LINK_ICONS, type LinkIconName } from '../../lib/link-icons';
import { LineIcon } from './LineIcon';

export function LinkIconView({ name }: { name: LinkIconName }) {
  const drawing = LINK_ICONS[name];
  if (drawing.kind === 'line') return <LineIcon name={drawing.icon} />;
  return (
    <svg
      className="ls-icon ls-link-icon ls-link-icon--brand"
      viewBox="0 0 24 24"
      width="24"
      height="24"
      fill="currentColor"
      aria-hidden="true"
    >
      <path d={drawing.path} transform="translate(3 3) scale(0.75)" />
    </svg>
  );
}
