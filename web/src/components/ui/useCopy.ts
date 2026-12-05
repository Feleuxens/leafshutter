// Copies text to the clipboard and says so for a moment. Where the browser
// doesn't allow it, the text is shown in a prompt to copy by hand.
import { useState } from 'react';

export function useCopy(): [copied: boolean, copy: (text: string, label: string) => Promise<void>] {
  const [copied, setCopied] = useState(false);
  async function copy(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 2500);
    } catch {
      window.prompt(label, text);
    }
  }
  return [copied, copy];
}
