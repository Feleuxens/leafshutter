// The removal request form (#90): who asks, how to reply, and why. The
// photo is already chosen. Sent to the API, which needs the bot check.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import { t, type Language } from '../../i18n/public';

interface Props {
  lang: Language;
  /** The album's and the photo's short IDs. */
  album: string;
  item: string;
  /** The secret from the album's URL, for unlisted albums. */
  secret?: string;
  /** The operator's privacy policy, when one is set. */
  privacyUrl?: string;
  /** The photo's page. */
  back: string;
}

type State = 'editing' | 'sending' | 'sent';
type Problem = 'invalid' | 'tooMany' | 'failed';

export function RemovalForm({ lang, album, item, secret, privacyUrl, back }: Props) {
  const [name, setName] = useState('');
  const [contact, setContact] = useState('');
  const [reason, setReason] = useState('');
  const [state, setState] = useState<State>('editing');
  const [problem, setProblem] = useState<Problem>();

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!name.trim() || !contact.trim() || !reason.trim()) {
      setProblem('invalid');
      return;
    }
    setState('sending');
    setProblem(undefined);
    try {
      const { error, response } = await browserApi().POST('/api/v1/removal-requests', {
        params: { header: await csrfHeader() },
        body: { album, item, secret: secret ?? null, name, contact, reason },
      });
      if (!error) {
        setState('sent');
        return;
      }
      if (error.error === 'check_required') {
        // The check expired while the form was open: solve it again.
        window.location.reload();
        return;
      }
      setProblem(
        response.status === 429 ? 'tooMany' : response.status === 422 ? 'invalid' : 'failed',
      );
    } catch {
      setProblem('failed');
    }
    setState('editing');
  }

  if (state === 'sent') {
    return (
      <div className="ls-removal-sent" role="status">
        <p>{t(lang, 'removal.sent')}</p>
        <a className="ls-button ls-button--secondary" href={back}>
          {t(lang, 'removal.back')}
        </a>
      </div>
    );
  }

  return (
    <form className="ls-removal-form" onSubmit={(e) => void submit(e)} noValidate>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'removal.name')}</span>
        <input
          name="name"
          autoComplete="name"
          required
          maxLength={200}
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'removal.contact')}</span>
        <input
          name="contact"
          autoComplete="email"
          required
          maxLength={300}
          value={contact}
          onChange={(e) => setContact(e.target.value)}
        />
        <span className="ls-field-hint">{t(lang, 'removal.contactHint')}</span>
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'removal.reason')}</span>
        <textarea
          name="reason"
          required
          rows={4}
          maxLength={2000}
          value={reason}
          onChange={(e) => setReason(e.target.value)}
        />
      </label>
      <p className="ls-field-hint">
        {t(lang, 'removal.privacy')}
        {privacyUrl && (
          <>
            {' '}
            <a href={privacyUrl}>{t(lang, 'removal.privacyLink')}</a>
          </>
        )}
      </p>
      {problem && (
        <p className="ls-form-error" role="alert">
          {t(lang, `removal.problem.${problem}`)}
        </p>
      )}
      <button type="submit" className="ls-button ls-button--primary" disabled={state === 'sending'}>
        {t(lang, 'removal.send')}
      </button>
    </form>
  );
}
