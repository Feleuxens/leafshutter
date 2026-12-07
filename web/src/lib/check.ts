// The bot check from a page's point of view: the API answers album and
// photo requests with `check_required` (and the page's link preview) until
// the browser has solved it.
import type { components } from '../api/schema';

type Preview = components['schemas']['CheckPreview'];

/** The first `check_required` answer among `errors`: `{ preview }`, or
 * `undefined` when none of them asks for the check. */
export function checkRequired(...errors: unknown[]): { preview: Preview | null } | undefined {
  for (const error of errors) {
    if (
      error &&
      typeof error === 'object' &&
      (error as { error?: unknown }).error === 'check_required'
    ) {
      return { preview: ((error as { preview?: Preview }).preview ?? null) as Preview | null };
    }
  }
  return undefined;
}

/** The first `password_required` answer among `errors`: `{ title }` (the
 * album's, for the link preview; null for private albums), or `undefined`
 * when none of them asks for a password. */
export function passwordRequired(...errors: unknown[]): { title: string | null } | undefined {
  for (const error of errors) {
    if (
      error &&
      typeof error === 'object' &&
      (error as { error?: unknown }).error === 'password_required'
    ) {
      const preview = (error as { preview?: Preview | null }).preview;
      return { title: preview?.title ?? null };
    }
  }
  return undefined;
}
