// HTML snippets, custom CSS (#81) and custom JavaScript (#82): three fixed
// places for HTML, a stylesheet, a separate switch for JavaScript with what
// it means, and the other servers they may load from, per kind of file.
// Public pages only; the admin area never loads any of it. The server
// refuses scripts in snippets while the switch is off.
import { useState, type SubmitEvent } from 'react';

import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import type { CustomCode } from '../../lib/custom-code';
import { StatusLine, type Status } from './StatusLine';

type Sources = CustomCode['sources'];

interface Props {
  lang: Language;
  initial: CustomCode;
}

const SNIPPETS = ['head', 'body_start', 'footer'] as const;
const KINDS: (keyof Sources)[] = [
  'scripts',
  'styles',
  'images',
  'fonts',
  'connections',
  'frames',
  'media',
];

const lines = (text: string) =>
  text
    .split(/[\s,]+/)
    .map((s) => s.trim())
    .filter(Boolean);

export function CustomCodeSettings({ lang, initial }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [code, setCode] = useState(initial);
  const [sources, setSources] = useState(
    Object.fromEntries(KINDS.map((k) => [k, (initial.sources[k] ?? []).join('\n')])) as Record<
      keyof Sources,
      string
    >,
  );
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const set = (changes: Partial<CustomCode>) => setCode((c) => ({ ...c, ...changes }));

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const value: CustomCode = {
      ...code,
      sources: Object.fromEntries(KINDS.map((k) => [k, lines(sources[k])])) as Sources,
    };
    if (
      value.script_enabled &&
      !initial.script_enabled &&
      !window.confirm(tr('code.scriptConfirm'))
    ) {
      return;
    }
    setBusy(true);
    setStatus(undefined);
    const error = await saveSetting('site.custom_code', value);
    setBusy(false);
    setStatus(
      error === undefined
        ? { kind: 'ok', text: tr('code.saved') }
        : { kind: 'error', text: error || tr('settings.failed') },
    );
  }

  return (
    <form className="ls-form ls-code-settings" onSubmit={(e) => void save(e)}>
      <section className="ls-card ls-settings-card">
        <h2>{tr('code.snippets')}</h2>
        <p className="ls-field-hint">{tr('code.snippetsHint')}</p>
        {SNIPPETS.map((place) => (
          <label key={place} className="ls-field">
            <span className="ls-field-label">{tr(`code.place.${place}`)}</span>
            <textarea
              className="ls-code-input"
              rows={4}
              spellCheck={false}
              autoCapitalize="off"
              value={code[place]}
              onChange={(e) => set({ [place]: e.target.value })}
            />
          </label>
        ))}
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('code.css')}</h2>
        <p className="ls-field-hint">{tr('code.cssHint')}</p>
        <label className="ls-field">
          <span className="ls-field-label">{tr('code.cssLabel')}</span>
          <textarea
            className="ls-code-input"
            rows={8}
            spellCheck={false}
            autoCapitalize="off"
            value={code.css}
            onChange={(e) => set({ css: e.target.value })}
          />
        </label>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('code.script')}</h2>
        <p className="ls-field-hint ls-code-warning">{tr('code.scriptWarning')}</p>
        <label className="ls-check">
          <input
            type="checkbox"
            checked={code.script_enabled}
            onChange={(e) => set({ script_enabled: e.target.checked })}
          />
          <span>
            {tr('code.scriptEnabled')}
            <small className="ls-field-hint">{tr('code.scriptEnabledHint')}</small>
          </span>
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('code.scriptLabel')}</span>
          <textarea
            className="ls-code-input"
            rows={8}
            spellCheck={false}
            autoCapitalize="off"
            disabled={!code.script_enabled}
            value={code.script}
            onChange={(e) => set({ script: e.target.value })}
          />
        </label>
      </section>

      <section className="ls-card ls-settings-card">
        <h2>{tr('code.sources')}</h2>
        <p className="ls-field-hint">{tr('code.sourcesHint')}</p>
        <div className="ls-settings-grid">
          {KINDS.map((kind) => (
            <label key={kind} className="ls-field">
              <span className="ls-field-label">{tr(`code.kind.${kind}`)}</span>
              <textarea
                rows={2}
                spellCheck={false}
                autoCapitalize="off"
                placeholder="https://stats.example.com"
                value={sources[kind]}
                onChange={(e) => setSources((s) => ({ ...s, [kind]: e.target.value }))}
              />
            </label>
          ))}
        </div>
        <p className="ls-field-hint">{tr('code.sourcesFormat')}</p>
      </section>

      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {busy ? tr('settings.saving') : tr('settings.save')}
        </button>
      </div>
    </form>
  );
}
