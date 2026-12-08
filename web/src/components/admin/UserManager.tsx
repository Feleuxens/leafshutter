// Users and invites, for admins. Admins change only users below their own
// role; the API decides, `manageable` says what to offer. Invite and reset
// links are shown once, with a copy button: only their hash is stored. With
// email set up, an invite can also go straight to the invitee's address.
import { useState } from 'react';

import type { Role } from '../../admin/nav';
import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { messages, t, type Language, type MessageKey } from '../../i18n';
import { dateTimeFormat } from '../../lib/format';
import { useCopy } from '../ui/useCopy';
import { DataExports, type DataExport } from './DataExports';

type UserEntry = components['schemas']['UserEntry'];
type Invite = components['schemas']['InviteEntry'];

interface Props {
  lang: Language;
  role: Role;
  users: UserEntry[];
  invites: Invite[];
  /** Email is set up: invites can be sent by email. */
  emailReady: boolean;
  /** The user whose data exports to show at first (`?export=` from the
   * email that says an export is ready), with their exports. */
  exportUser?: { id: string; exports: DataExport[] };
}

const RANKS: Role[] = ['viewer', 'editor', 'admin', 'owner'];
const LANGUAGES = Object.keys(messages) as Language[];
const below = (role: Role) => RANKS.slice(0, RANKS.indexOf(role));

export function UserManager({
  lang,
  role,
  users: initialUsers,
  invites: initialInvites,
  emailReady,
  exportUser,
}: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [exportFor, setExportFor] = useState<
    { id: string; name: string; exports: DataExport[] } | undefined
  >(() => {
    const user = initialUsers.find((u) => u.id === exportUser?.id);
    return user && exportUser && { name: user.display_name, ...exportUser };
  });

  /** Opens the export card for `user`, with their exports; closes it when
   * it is open. */
  async function toggleExports(user: UserEntry) {
    if (exportFor?.id === user.id) {
      setExportFor(undefined);
      return;
    }
    const { data } = await browserApi()
      .GET('/api/v1/admin/users/{id}/exports', { params: { path: { id: user.id } } })
      .catch(() => ({ data: undefined }));
    if (!data) {
      setStatus(tr('settings.failed'));
      return;
    }
    setExportFor({ id: user.id, name: user.display_name, exports: data });
  }
  const [users, setUsers] = useState(initialUsers);
  const [invites, setInvites] = useState(initialInvites);
  const [link, setLink] = useState<{
    label: string;
    url: string;
    expires: string;
    emailedTo?: string;
  }>();
  const [copied, copyText] = useCopy();
  const [status, setStatus] = useState<string>();
  const [inviteRole, setInviteRole] = useState<Role>('viewer');
  const [days, setDays] = useState(7);
  const [inviteEmail, setInviteEmail] = useState('');
  const [inviteLang, setInviteLang] = useState<Language>(lang);
  const date = dateTimeFormat(lang);
  const assignable = below(role);
  // Admins may invite their own role too, never an owner.
  const invitable = RANKS.filter((r) => r !== 'owner' && RANKS.indexOf(r) <= RANKS.indexOf(role));
  const roleName = (r: string) => tr(`admin.role.${r}` as MessageKey);

  function show(label: string, data: components['schemas']['SecretLink'], emailedTo?: string) {
    setLink({
      label,
      url: new URL(data.path, window.location.origin).href,
      expires: date.format(new Date(data.expires_at)),
      emailedTo: data.emailed ? emailedTo : undefined,
    });
  }

  async function reloadInvites() {
    const { data } = await browserApi().GET('/api/v1/admin/invites');
    if (data) setInvites(data);
  }

  async function change(user: UserEntry, changes: components['schemas']['UserChanges']) {
    if (
      changes.deactivated &&
      !window.confirm(tr('users.deactivateConfirm', { name: user.display_name }))
    )
      return;
    setStatus(undefined);
    const { response } = await browserApi()
      .PATCH('/api/v1/admin/users/{id}', {
        params: { path: { id: user.id }, header: await csrfHeader() },
        body: changes,
      })
      .catch(() => ({ response: undefined }));
    if (!response?.ok) {
      setStatus(tr('settings.failed'));
      return;
    }
    setUsers((list) =>
      list.map((u) =>
        u.id === user.id
          ? {
              ...u,
              role: changes.role ?? u.role,
              deactivated: changes.deactivated ?? u.deactivated,
            }
          : u,
      ),
    );
  }

  async function resetLink(user: UserEntry) {
    setStatus(undefined);
    const { data } = await browserApi()
      .POST('/api/v1/admin/users/{id}/password-reset', {
        params: { path: { id: user.id }, header: await csrfHeader() },
      })
      .catch(() => ({ data: undefined }));
    if (data) show(tr('users.resetFor', { name: user.display_name }), data);
    else setStatus(tr('settings.failed'));
  }

  async function invite() {
    setStatus(undefined);
    const email = emailReady ? inviteEmail.trim() : '';
    const { data, error } = await browserApi()
      .POST('/api/v1/admin/invites', {
        params: { header: await csrfHeader() },
        body: {
          role: inviteRole,
          expires_in_days: days,
          ...(email ? { email, language: inviteLang } : {}),
        },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    if (!data) {
      setStatus(error?.message ?? tr('settings.failed'));
      return;
    }
    show(tr('users.inviteFor', { role: roleName(inviteRole) }), data, email);
    setInviteEmail('');
    await reloadInvites();
  }

  async function revoke(id: string) {
    if (!window.confirm(tr('users.revokeConfirm'))) return;
    const { response } = await browserApi()
      .DELETE('/api/v1/admin/invites/{id}', {
        params: { path: { id }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    if (response?.ok) setInvites((list) => list.filter((i) => i.id !== id));
    else setStatus(tr('settings.failed'));
  }

  async function copy() {
    if (link) await copyText(link.url, link.label);
  }

  return (
    <div className="ls-users">
      {link && (
        <div className="ls-secret-link" role="status">
          <strong>{link.label}</strong>
          <p className="ls-field-hint">
            {link.emailedTo
              ? tr('users.linkEmailed', { address: link.emailedTo, expires: link.expires })
              : tr('users.linkOnce', { expires: link.expires })}
          </p>
          <div className="ls-secret-link-row">
            <input
              readOnly
              value={link.url}
              aria-label={link.label}
              onFocus={(e) => e.target.select()}
            />
            <button
              type="button"
              className="ls-button ls-button--primary"
              onClick={() => void copy()}
            >
              {copied ? tr('share.copied') : tr('users.copy')}
            </button>
          </div>
        </div>
      )}
      <p className="ls-form-error" role="alert">
        {status}
      </p>

      <section className="ls-admin-section" aria-labelledby="ls-invites">
        <h2 id="ls-invites" className="ls-admin-subtitle">
          {tr('users.invites')}
        </h2>
        <div className="ls-invite-form">
          <label className="ls-field">
            <span className="ls-field-label">{tr('users.role')}</span>
            <select value={inviteRole} onChange={(e) => setInviteRole(e.target.value as Role)}>
              {invitable.map((r) => (
                <option key={r} value={r}>
                  {roleName(r)}
                </option>
              ))}
            </select>
          </label>
          <label className="ls-field">
            <span className="ls-field-label">{tr('users.validDays')}</span>
            <input
              type="number"
              min={1}
              max={30}
              value={days}
              onChange={(e) => setDays(Math.min(30, Math.max(1, Number(e.target.value) || 7)))}
            />
          </label>
          {emailReady && (
            <>
              <label className="ls-field">
                <span className="ls-field-label">{tr('users.inviteEmail')}</span>
                <input
                  type="email"
                  value={inviteEmail}
                  autoCapitalize="none"
                  spellCheck={false}
                  placeholder={tr('users.inviteEmailOptional')}
                  onChange={(e) => setInviteEmail(e.target.value)}
                />
              </label>
              {inviteEmail.trim() && (
                <label className="ls-field">
                  <span className="ls-field-label">{tr('users.inviteLanguage')}</span>
                  <select
                    value={inviteLang}
                    onChange={(e) => setInviteLang(e.target.value as Language)}
                  >
                    {LANGUAGES.map((l) => (
                      <option key={l} value={l}>
                        {tr(`site.language.${l}` as MessageKey)}
                      </option>
                    ))}
                  </select>
                </label>
              )}
            </>
          )}
          <button
            type="button"
            className="ls-button ls-button--primary"
            onClick={() => void invite()}
          >
            {tr(emailReady && inviteEmail.trim() ? 'users.inviteSend' : 'users.invite')}
          </button>
        </div>
        {!emailReady && <p className="ls-field-hint">{tr('users.noEmail')}</p>}
        {invites.length > 0 && (
          <table className="ls-table">
            <thead>
              <tr>
                <th>{tr('users.role')}</th>
                <th>{tr('users.invitedBy')}</th>
                <th>{tr('users.expires')}</th>
                <th>
                  <span className="ls-visually-hidden">{tr('users.actions')}</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {invites.map((i) => (
                <tr key={i.id}>
                  <td>{roleName(i.role)}</td>
                  <td>{i.created_by ?? '–'}</td>
                  <td>{date.format(new Date(i.expires_at))}</td>
                  <td>
                    <button
                      type="button"
                      className="ls-link-button"
                      onClick={() => void revoke(i.id)}
                    >
                      {tr('users.revoke')}
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="ls-admin-section" aria-labelledby="ls-user-list">
        <h2 id="ls-user-list" className="ls-admin-subtitle">
          {tr('users.people', { count: String(users.length) })}
        </h2>
        <table className="ls-table ls-user-table">
          <thead>
            <tr>
              <th>{tr('users.name')}</th>
              <th>{tr('users.role')}</th>
              <th>{tr('users.secondStep')}</th>
              <th>{tr('users.lastSeen')}</th>
              <th>
                <span className="ls-visually-hidden">{tr('users.actions')}</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {users.map((u) => (
              <tr key={u.id} data-deactivated={u.deactivated || undefined}>
                <td>
                  <strong>{u.display_name}</strong>
                  <span className="ls-user-sub">
                    @{u.username} · {u.email}
                  </span>
                  {u.deactivated && <span className="ls-badge">{tr('users.deactivated')}</span>}
                </td>
                <td>
                  {u.manageable ? (
                    <select
                      aria-label={tr('users.roleOf', { name: u.display_name })}
                      value={u.role}
                      onChange={(e) => void change(u, { role: e.target.value })}
                    >
                      {assignable.map((r) => (
                        <option key={r} value={r}>
                          {roleName(r)}
                        </option>
                      ))}
                    </select>
                  ) : (
                    roleName(u.role)
                  )}
                </td>
                <td>
                  {[
                    u.passkeys > 0 ? tr('users.passkeys', { count: String(u.passkeys) }) : '',
                    u.totp ? tr('users.totp') : '',
                  ]
                    .filter(Boolean)
                    .join(' · ') || tr('users.noSecondStep')}
                  {u.second_factor_missing && (
                    <span className="ls-badge">{tr('users.secondStepMissing')}</span>
                  )}
                </td>
                <td>
                  {u.last_seen_at ? date.format(new Date(u.last_seen_at)) : tr('users.never')}
                </td>
                <td className="ls-user-actions">
                  <button
                    type="button"
                    className="ls-link-button"
                    aria-expanded={exportFor?.id === u.id}
                    onClick={() => void toggleExports(u)}
                  >
                    {tr('exports.forUser')}
                  </button>
                  {u.manageable && (
                    <>
                      <button
                        type="button"
                        className="ls-link-button"
                        onClick={() => void resetLink(u)}
                      >
                        {tr('users.resetLink')}
                      </button>
                      <button
                        type="button"
                        className="ls-link-button"
                        onClick={() => void change(u, { deactivated: !u.deactivated })}
                      >
                        {tr(u.deactivated ? 'users.reactivate' : 'users.deactivate')}
                      </button>
                    </>
                  )}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
      {exportFor && (
        <div className="ls-settings">
          <DataExports
            key={exportFor.id}
            lang={lang}
            initial={exportFor.exports}
            user={{ id: exportFor.id, name: exportFor.name }}
          />
        </div>
      )}
    </div>
  );
}
