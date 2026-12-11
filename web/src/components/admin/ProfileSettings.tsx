// The signed-in user's profile: name, username, bio, links, avatar, and
// the email address (which needs the current password). Links can show an
// icon, which the address suggests, before their text or alone. The avatar uploads
// on its own; the worker re-encodes it and removes its metadata.
import { useEffect, useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader, sendFile } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { followIcon } from '../../lib/link-icons';
import { LinkIconFields } from './LinkIconFields';
import { StatusLine, type Status } from './StatusLine';

type Profile = components['schemas']['Profile'];
type Link = components['schemas']['ProfileLink'];

const MAX_LINKS = 10;

interface Props {
  lang: Language;
  initial: Profile;
}

export function ProfileSettings({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [profile, setProfile] = useState(initial);
  const [status, setStatus] = useState<Status>();
  const [busy, setBusy] = useState(false);
  const [email, setEmail] = useState(initial.email);
  const [links, setLinks] = useState<Link[]>(initial.links);
  const changeLink = (i: number, change: (link: Link) => Link) =>
    setLinks((list) => list.map((l, j) => (j === i ? change(l) : l)));
  const move = (i: number, by: -1 | 1) =>
    setLinks((list) => {
      const next = [...list];
      [next[i], next[i + by]] = [next[i + by], next[i]];
      return next;
    });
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

  async function save(event: SubmitEvent<HTMLFormElement>) {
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
          // Rows left without an address are dropped, not refused.
          links: links.filter((l) => l.url.trim()),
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
      setLinks(data.links);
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
    const sent = await sendFile('PUT', '/api/v1/profile/avatar', file);
    if (!sent.ok) {
      setStatus({ kind: 'error', text: sent.message ?? tr('site.uploadFailed') });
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
    <>
      <section className="ls-card ls-settings-card" aria-labelledby="ls-avatar">
        <h2 id="ls-avatar">{tr('profile.avatar')}</h2>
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

      <form className="ls-settings" onSubmit={save}>
        <section className="ls-card ls-settings-card" aria-labelledby="ls-profile-fields">
          <h2 id="ls-profile-fields">{tr('profile.fields')}</h2>
          <label className="ls-field">
            <span className="ls-field-label">{tr('account.name')}</span>
            <input
              name="display_name"
              defaultValue={profile.display_name}
              maxLength={100}
              required
            />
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
        </section>
        <section className="ls-card ls-settings-card" aria-labelledby="ls-profile-links">
          <h2 id="ls-profile-links">{tr('profile.links')}</h2>
          <p className="ls-field-hint">{tr('profile.linksHint')}</p>
          <div className="ls-link-list">
            {links.length === 0 && <p className="ls-field-hint">{tr('site.links.none')}</p>}
            {links.map((link, i) => (
              <fieldset key={i} className="ls-link-row ls-link-row--profile">
                <legend className="ls-visually-hidden">
                  {tr('site.links.link', { n: String(i + 1) })}
                </legend>
                <label className="ls-field ls-link-url">
                  <span className="ls-field-label">{tr('site.links.url')}</span>
                  <input
                    value={link.url}
                    inputMode="url"
                    placeholder="https://"
                    maxLength={300}
                    onChange={(e) =>
                      changeLink(i, (l) => {
                        const icon = followIcon(l.icon, l.url, e.target.value);
                        return {
                          ...l,
                          url: e.target.value,
                          icon: icon ?? null,
                          icon_only: Boolean(icon && icon === l.icon && l.icon_only),
                        };
                      })
                    }
                  />
                </label>
                <label className="ls-field">
                  <span className="ls-field-label">{tr('profile.linkLabel')}</span>
                  <input
                    value={link.label ?? ''}
                    maxLength={60}
                    placeholder={tr('profile.linkLabelPlaceholder')}
                    onChange={(e) => changeLink(i, (l) => ({ ...l, label: e.target.value }))}
                  />
                </label>
                <div className="ls-link-tools">
                  <button
                    type="button"
                    className="ls-button ls-button--secondary ls-button--icon"
                    disabled={i === 0}
                    aria-label={tr('site.links.up')}
                    onClick={() => move(i, -1)}
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    className="ls-button ls-button--secondary ls-button--icon"
                    disabled={i === links.length - 1}
                    aria-label={tr('site.links.down')}
                    onClick={() => move(i, 1)}
                  >
                    ↓
                  </button>
                  <button
                    type="button"
                    className="ls-button ls-button--danger"
                    onClick={() => setLinks((list) => list.filter((_, j) => j !== i))}
                  >
                    {tr('site.links.remove')}
                  </button>
                </div>
                <LinkIconFields
                  lang={lang}
                  icon={link.icon}
                  iconOnly={link.icon_only}
                  onChange={(icon, iconOnly) =>
                    changeLink(i, (l) => ({ ...l, icon: icon ?? null, icon_only: iconOnly }))
                  }
                />
              </fieldset>
            ))}
            <button
              type="button"
              className="ls-button ls-button--secondary"
              disabled={links.length >= MAX_LINKS}
              onClick={() =>
                setLinks((list) => [...list, { url: '', label: '', icon: null, icon_only: false }])
              }
            >
              + {tr('site.links.add')}
            </button>
          </div>
        </section>
        <div className="ls-settings-actions">
          <StatusLine status={status} />
          <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
            {tr('profile.save')}
          </button>
        </div>
      </form>
    </>
  );
}
