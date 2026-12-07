// Whether admin and owner accounts need a second factor (#19). Those
// without one add it at their next sign-in, before they get a session.
import { useState } from 'react';

import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { StatusLine, type Status } from './StatusLine';

interface Props {
  lang: Language;
  required: boolean;
}

export function SecondFactorPolicy({ lang, required: initial }: Props) {
  const tr = (k: MessageKey) => t(lang, k);
  const [required, setRequired] = useState(initial);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();

  async function change(value: boolean) {
    setBusy(true);
    setStatus(undefined);
    const error = await saveSetting('auth.require_second_factor', value);
    setBusy(false);
    if (error !== undefined) {
      setStatus({ kind: 'error', text: error || tr('settings.failed') });
      return;
    }
    setRequired(value);
    setStatus({ kind: 'ok', text: tr('site.saved') });
  }

  return (
    <section className="ls-card ls-settings-card" aria-labelledby="ls-second-factor-policy">
      <h2 id="ls-second-factor-policy">{tr('users.policyTitle')}</h2>
      <label className="ls-check">
        <input
          type="checkbox"
          checked={required}
          disabled={busy}
          onChange={(e) => void change(e.target.checked)}
        />
        <span>
          {tr('users.policyRequire')}
          <small className="ls-field-hint">{tr('users.policyHint')}</small>
        </span>
      </label>
      <StatusLine status={status} />
    </section>
  );
}
