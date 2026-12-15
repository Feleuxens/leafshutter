// API tokens (#20): the user makes tokens for scripts and tools, with a
// name, scopes and an optional expiry, sees when each was last used, and
// revokes them. A new token is shown once; the server keeps only its hash.
import { useState, type SubmitEvent } from 'react';

import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { dateTimeFormat } from '../../lib/format';
import { StatusLine, type Status } from './StatusLine';

type Token = components['schemas']['ApiToken'];
type Scope = components['schemas']['TokenScope'];

const SCOPES: { scope: Scope; label: MessageKey; hint: MessageKey }[] = [
  { scope: 'albums:read', label: 'tokens.scope.albumsRead', hint: 'tokens.scope.albumsReadHint' },
  {
    scope: 'albums:write',
    label: 'tokens.scope.albumsWrite',
    hint: 'tokens.scope.albumsWriteHint',
  },
  {
    scope: 'media:upload',
    label: 'tokens.scope.mediaUpload',
    hint: 'tokens.scope.mediaUploadHint',
  },
  {
    scope: 'media:originals',
    label: 'tokens.scope.mediaOriginals',
    hint: 'tokens.scope.mediaOriginalsHint',
  },
];

interface Props {
  lang: Language;
  initial: Token[];
}

export function TokenManager({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [tokens, setTokens] = useState(initial);
  const [name, setName] = useState('');
  const [scopes, setScopes] = useState<Scope[]>(['albums:read']);
  const [expires, setExpires] = useState('');
  const [created, setCreated] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const date = dateTimeFormat(lang);

  function toggle(scope: Scope, on: boolean) {
    setScopes((list) => (on ? [...list, scope] : list.filter((s) => s !== scope)));
  }

  async function create(event: SubmitEvent) {
    event.preventDefault();
    if (scopes.length === 0) {
      setStatus({ kind: 'error', text: tr('tokens.needScope') });
      return;
    }
    setBusy(true);
    setStatus(undefined);
    setCreated(undefined);
    // The end of the chosen day, in the visitor's time zone.
    const expiresAt = expires ? new Date(`${expires}T23:59:59`).toISOString() : null;
    const { data, error } = await browserApi()
      .POST('/api/v1/auth/tokens', {
        params: { header: await csrfHeader() },
        body: { name, scopes, expires_at: expiresAt },
      })
      .catch(() => ({ data: undefined, error: undefined }));
    setBusy(false);
    if (!data) {
      setStatus({ kind: 'error', text: error?.message || tr('settings.failed') });
      return;
    }
    const { token, ...entry } = data;
    setTokens((list) => [entry, ...list]);
    setCreated(token);
    setName('');
    setExpires('');
  }

  async function revoke(token: Token) {
    if (!window.confirm(tr('tokens.revokeConfirm', { name: token.name }))) return;
    setBusy(true);
    setStatus(undefined);
    const { response } = await browserApi()
      .DELETE('/api/v1/auth/tokens/{id}', {
        params: { path: { id: token.id }, header: await csrfHeader() },
      })
      .catch(() => ({ response: undefined }));
    setBusy(false);
    if (!response?.ok) {
      setStatus({ kind: 'error', text: tr('settings.failed') });
      return;
    }
    setTokens((list) => list.filter((x) => x.id !== token.id));
    setStatus({ kind: 'ok', text: tr('tokens.revoked', { name: token.name }) });
  }

  const scopeLabel = (scope: Scope) =>
    tr(SCOPES.find((s) => s.scope === scope)?.label ?? 'tokens.title');

  return (
    <section className="ls-card ls-settings-card" aria-labelledby="ls-tokens">
      <h2 id="ls-tokens">{tr('tokens.title')}</h2>
      <p className="ls-field-hint">{tr('tokens.hint')}</p>
      {tokens.length > 0 && (
        <ul className="ls-overview-list" role="list">
          {tokens.map((token) => (
            <li key={token.id} className="ls-session">
              <span className="ls-session-about">
                <strong>{token.name}</strong>
                {token.expired && (
                  <span className="ls-status ls-status--error">{tr('tokens.expired')}</span>
                )}
                <span className="ls-meta">
                  <code>{token.hint}…</code> · {token.scopes.map(scopeLabel).join(', ')}
                </span>
                <span className="ls-meta">
                  {token.last_used_at
                    ? tr('tokens.lastUsed', { at: date.format(new Date(token.last_used_at)) })
                    : tr('tokens.neverUsed')}
                  {token.expires_at &&
                    ` · ${tr('tokens.expires', { at: date.format(new Date(token.expires_at)) })}`}
                </span>
              </span>
              <button
                type="button"
                className="ls-button ls-button--secondary"
                disabled={busy}
                onClick={() => void revoke(token)}
              >
                {tr('tokens.revoke')}
              </button>
            </li>
          ))}
        </ul>
      )}
      {created && (
        <div className="ls-field" role="status">
          <span className="ls-field-label">{tr('tokens.created')}</span>
          <input readOnly value={created} onFocus={(e) => e.target.select()} />
          <span className="ls-field-hint">{tr('tokens.createdHint')}</span>
        </div>
      )}
      <form className="ls-form" onSubmit={(e) => void create(e)}>
        <h3>{tr('tokens.new')}</h3>
        <label className="ls-field">
          <span className="ls-field-label">{tr('tokens.name')}</span>
          <input value={name} required maxLength={100} onChange={(e) => setName(e.target.value)} />
          <span className="ls-field-hint">{tr('tokens.nameHint')}</span>
        </label>
        <fieldset className="ls-field">
          <legend className="ls-field-label">{tr('tokens.scopes')}</legend>
          {SCOPES.map(({ scope, label, hint }) => (
            <label key={scope} className="ls-check">
              <input
                type="checkbox"
                checked={scopes.includes(scope)}
                onChange={(e) => toggle(scope, e.target.checked)}
              />
              <span>
                {tr(label)} <code>{scope}</code>
                <span className="ls-field-hint">{tr(hint)}</span>
              </span>
            </label>
          ))}
        </fieldset>
        <label className="ls-field">
          <span className="ls-field-label">{tr('tokens.expiry')}</span>
          <input type="date" value={expires} onChange={(e) => setExpires(e.target.value)} />
          <span className="ls-field-hint">{tr('tokens.expiryHint')}</span>
        </label>
        <div className="ls-settings-actions">
          <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
            {tr('tokens.create')}
          </button>
        </div>
      </form>
      <StatusLine status={status} />
    </section>
  );
}
