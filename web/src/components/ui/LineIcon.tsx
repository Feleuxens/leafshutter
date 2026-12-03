// The same line icons as Icon.astro, for React islands. Decorative.
import { ICONS, type IconName } from './icons';

export function LineIcon({ name }: { name: IconName }) {
  return (
    <svg
      className="ls-icon"
      viewBox="0 0 24 24"
      width="24"
      height="24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.75}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      dangerouslySetInnerHTML={{ __html: ICONS[name] }}
    />
  );
}
