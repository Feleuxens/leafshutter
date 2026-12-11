// Unsaved form changes that survive switching tabs and reloading (session
// storage), and a warning before leaving with them. A draft is used only if
// the saved values haven't changed elsewhere since it was made.
import { useEffect, useState } from 'react';

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

function restore<T>(key: string, initial: T): T {
  try {
    const stored = sessionStorage.getItem(key);
    if (stored) {
      const draft = JSON.parse(stored) as { base: T; values: T };
      if (same(draft.base, initial)) return draft.values;
    }
  } catch {
    // Unreadable draft: start from the saved values.
  }
  return initial;
}

/** Asks before the page is left while `active`. */
export function useLeaveWarning(active: boolean): void {
  useEffect(() => {
    if (!active) return;
    const onLeave = (event: BeforeUnloadEvent) => {
      // Every current browser asks on preventDefault(); the deprecated
      // returnValue was only needed by Chrome before version 119.
      event.preventDefault();
    };
    window.addEventListener('beforeunload', onLeave);
    return () => window.removeEventListener('beforeunload', onLeave);
  }, [active]);
}

/**
 * Form values with a saved state. Use in components rendered in the browser
 * only (client:only), since the first values come from session storage.
 */
export function useDraft<T>(key: string, initial: T) {
  const [saved, setSaved] = useState(initial);
  const [values, setValues] = useState<T>(() => restore(key, initial));
  const dirty = !same(values, saved);

  useEffect(() => {
    if (dirty) sessionStorage.setItem(key, JSON.stringify({ base: saved, values }));
    else sessionStorage.removeItem(key);
  }, [dirty, key, saved, values]);
  useLeaveWarning(dirty);

  /** The current values are saved: forget the draft now, before any navigation. */
  function commit() {
    sessionStorage.removeItem(key);
    setSaved(values);
  }

  return { values, setValues, saved, setSaved, dirty, commit };
}
