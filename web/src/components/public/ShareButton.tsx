// Share: the device's share sheet where there is one, otherwise the link is
// copied. The link is the page's own address, including an unlisted secret.
import { useState } from 'react';

interface Props {
  title: string;
  label: string;
  copied: string;
  className?: string;
  url?: string;
}

export function ShareButton({
  title,
  label,
  copied,
  className = 'ls-button ls-button--secondary ls-button--icon',
  url,
}: Props) {
  const [done, setDone] = useState(false);
  async function share() {
    const link = url ? new URL(url, window.location.href).href : window.location.href;
    if (navigator.share) {
      try {
        await navigator.share({ title, url: link });
        return;
      } catch (error) {
        if ((error as DOMException).name === 'AbortError') return;
      }
    }
    try {
      await navigator.clipboard.writeText(link);
      setDone(true);
      window.setTimeout(() => setDone(false), 2500);
    } catch {
      window.prompt(label, link);
    }
  }
  return (
    <button
      type="button"
      className={className}
      onClick={() => void share()}
      aria-label={label}
      title={label}
    >
      <svg
        className="ls-icon"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth={1.75}
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <path d="M12 3v12M12 3 8 7M12 3l4 4M5 12v7a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-7" />
      </svg>
      <span className="ls-visually-hidden" role="status">
        {done ? copied : ''}
      </span>
      {done && (
        <span className="ls-toast" aria-hidden="true">
          {copied}
        </span>
      )}
    </button>
  );
}
