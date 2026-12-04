// The signed-in user's profile: name, username, bio, website, avatar, and
// the email address (which needs the current password). The avatar uploads
// on its own; the worker re-encodes it and removes its metadata.
import { useEffect, useState, type FormEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';

type Profile = components['schemas']['Profile'];

interface Props {
  lang: Language;
  initial: Profile;
}

export function ProfileSettings({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [profile, setProfile] = useState(initial);
  const [status, setStatus] = useState<{ kind: 'ok' | 'error'; text: string }>();
  const [busy, setBusy] = useState(false);
  const [email, setEmail] = useState(initial.email);
  const emailChanged = email.trim().toLowerCase() !== profile.email.toLowerCase();

  // While the worker processes a new avatar, check back every second.
  useEffect(() => {
    if (!profile.avatar_processing) return;
    const timer = window.setInterval(async () => {
      const { data } = await browserApi()
        .GET('/api/v1/profile')
        .catch(() => ({ data: undefined }));
      if (data && !data.avatar_processing) setProfile(data);
    }, 1000);
    return () => window.clearInterval(timer);
  }, [profile.avatar_processing]);

  async function save(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    const value = (name: string) => String(form.get(name) ?? '');
    setBusy(true);
    setStatus(undefined);
    const { data, error, response } = await browserApi()
      .PATCH('/api/v1/profile', {
        params: { header: await csrfHeader() },
        body: {
          display_name: value('display_name'),
          username: value('username'),
          bio: value('bio'),
          website: value('website'),
          ...(emailChanged
            ? { email: email.trim(), current_password: value('current_password') }
            : {}),
        },
      })
      .catch(() => ({ data: undefined, error: undefined, response: undefined }));
    setBusy(false);
    if (data) {
      setProfile(data);
      setEmail(data.email);
      setStatus({ kind: 'ok', text: tr('profile.saved') });
      return;
    }
    const text =
      response?.status === 401
        ? tr('profile.wrongPassword')
        : (error?.message ?? tr('settings.failed'));
    setStatus({ kind: 'error', text });
  }

  async function upload(file: File) {
    setStatus(undefined);
    const response = await fetch('/api/v1/profile/avatar', {
      method: 'PUT',
      headers: {
        'X-CSRF-Token': (await csrfHeader())['X-CSRF-Token'],
        'Content-Type': 'application/octet-stream',
      },
      body: file,
    }).catch(() => undefined);
    if (!response?.ok) {
      const body = await response?.json().catch(() => undefined);
      setStatus({ kind: 'error', text: body?.message ?? tr('site.uploadFailed') });
      return;
    }
    setProfile((p) => ({ ...p, avatar_processing: true, avatar_error: null }));
  }

  async function removeAvatar() {
    await browserApi()
      .DELETE('/api/v1/profile/avatar', { params: { header: await csrfHeader() } })
      .catch(() => undefined);
    setProfile((p) => ({ ...p, avatar: null, avatar_processing: false, avatar_error: null }));
  }

  return (
    <div className="ls-profile-settings">
      <section className="ls-admin-section" aria-labelledby="ls-avatar">
        <h2 id="ls-avatar" className="ls-admin-subtitle">
          {tr('profile.avatar')}
        </h2>
        <div className="ls-avatar-row">
          <div className="ls-avatar ls-avatar--large" aria-hidden="true">
            {profile.avatar ? (
              <img src={profile.avatar} alt="" width={96} height={96} />
            ) : (
              <span>{profile.display_name.slice(0, 1).toUpperCase()}</span>
            )}
          </div>
          <div className="ls-avatar-actions">
            <label className="ls-button ls-button--secondary">
              {tr('profile.avatarUpload')}
              <input
                type="file"
                className="ls-visually-hidden"
                accept="image/jpeg,image/png,image/webp,image/avif,image/heic,image/heif,image/tiff"
                onChange={(e) => {
                  const file = e.target.files?.[0];
                  if (file) void upload(file);
                  e.target.value = '';
                }}
              />
            </label>
            {profile.avatar && (
              <button type="button" className="ls-link-button" onClick={() => void removeAvatar()}>
                {tr('profile.avatarRemove')}
              </button>
            )}
            <p className="ls-field-hint" role="status">
              {profile.avatar_processing
                ? tr('profile.avatarProcessing')
                : (profile.avatar_error ?? tr('profile.avatarHint'))}
            </p>
          </div>
        </div>
      </section>

      <form className="ls-form ls-admin-section" onSubmit={save}>
        <label className="ls-field">
          <span className="ls-field-label">{tr('account.name')}</span>
          <input name="display_name" defaultValue={profile.display_name} maxLength={100} required />
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('account.username')}</span>
          <input
            name="username"
            defaultValue={profile.username}
            autoCapitalize="none"
            spellCheck={false}
            pattern="[a-z0-9][a-z0-9_\-]{1,31}"
            required
          />
          <span className="ls-field-hint">
            {tr('profile.usernameHint', { username: profile.username })}
          </span>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('profile.bio')}</span>
          <textarea name="bio" defaultValue={profile.bio} maxLength={500} rows={3} />
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('profile.website')}</span>
          <input
            name="website"
            type="url"
            inputMode="url"
            placeholder="https://"
            defaultValue={profile.website ?? ''}
            maxLength={300}
          />
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('account.email')}</span>
          <input
            name="email"
            type="email"
            autoComplete="email"
            value={email}
            onChange={(e) => setEmail(e.target.value)}
            required
          />
          <span className="ls-field-hint">{tr('account.emailHint')}</span>
        </label>
        {emailChanged && (
          <label className="ls-field">
            <span className="ls-field-label">{tr('profile.currentPassword')}</span>
            <input
              name="current_password"
              type="password"
              autoComplete="current-password"
              required
            />
            <span className="ls-field-hint">{tr('profile.currentPasswordHint')}</span>
          </label>
        )}
        <p
          className={status?.kind === 'error' ? 'ls-form-error' : 'ls-settings-status'}
          role="status"
        >
          {status?.text}
        </p>
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {tr('profile.save')}
        </button>
      </form>
    </div>
  );
}
