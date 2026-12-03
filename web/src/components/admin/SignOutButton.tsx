// Ends the session and returns to the sign-in page.
import { useState } from 'react';

import { browserApi, csrfHeader, setCsrf } from '../../api/browser';

export function SignOutButton({ label }: { label: string }) {
  const [busy, setBusy] = useState(false);
  async function signOut() {
    setBusy(true);
    try {
      await browserApi().POST('/api/v1/auth/sign-out', { params: { header: await csrfHeader() } });
    } finally {
      setCsrf(undefined);
      window.location.assign('/admin/sign-in');
    }
  }
  return (
    <button className="ls-admin-signout" type="button" onClick={signOut} disabled={busy}>
      {label}
    </button>
  );
}
