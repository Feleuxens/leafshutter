// Show albums on other websites (#107): which websites may load the feed
// from scripts, and the embed snippet and feed addresses, ready to copy,
// for a number of albums and a category the admin chooses.
import { useState, type SubmitEvent } from 'react';

import { saveSetting } from '../../api/browser';
import { t, type Language, type MessageKey } from '../../i18n';
import { embedSnippet, feedUrls, parseOrigins } from '../../lib/embed-snippet';
import { useCopy } from '../ui/useCopy';
import { StatusLine, type Status } from './StatusLine';

interface Category {
  slug: string;
  names: Record<string, string>;
}

interface Props {
  lang: Language;
  /** `feeds.allowed_origins`. */
  initial: string[];
  /** The site's address, for the snippet and the feed addresses. */
  origin: string;
  /** `LEAFSHUTTER_PUBLIC_URL` is set, so the JSON feed has full addresses. */
  publicUrlSet: boolean;
  categories: Category[];
}

function CopyBox({
  text,
  label,
  lang,
  block = false,
}: {
  text: string;
  label: string;
  lang: Language;
  /** Keeps line breaks, for code. */
  block?: boolean;
}) {
  const [copied, copy] = useCopy();
  return (
    <div className="ls-link-box">
      <code className={block ? 'ls-link-box-code' : undefined}>{text}</code>
      <button
        type="button"
        className="ls-button ls-button--secondary"
        aria-label={`${t(lang, 'feeds.copy')}: ${label}`}
        onClick={() => void copy(text, label)}
      >
        {copied ? t(lang, 'share.copied') : t(lang, 'feeds.copy')}
      </button>
    </div>
  );
}

export function FeedSettings({ lang, initial, origin, publicUrlSet, categories }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [text, setText] = useState(initial.join('\n'));
  const [saved, setSaved] = useState(initial.join('\n'));
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const [limit, setLimit] = useState(6);
  const [category, setCategory] = useState('');

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const origins = parseOrigins(text);
    if ('invalid' in origins) {
      setStatus({ kind: 'error', text: tr('feeds.invalid', { value: origins.invalid }) });
      return;
    }
    setBusy(true);
    setStatus(undefined);
    const error = await saveSetting('feeds.allowed_origins', origins.list);
    setBusy(false);
    if (error !== undefined) {
      setStatus({ kind: 'error', text: error || tr('settings.failed') });
      return;
    }
    const normalized = origins.list.join('\n');
    setText(normalized);
    setSaved(normalized);
    setStatus({ kind: 'ok', text: tr('feeds.saved') });
  }

  const choice = { limit, category: category || undefined };
  const urls = feedUrls(origin, choice);
  const snippet = embedSnippet(origin, choice);
  const listed = saved.trim() !== '';

  return (
    <form className="ls-card ls-settings-card ls-form" onSubmit={(e) => void save(e)}>
      <h2>{tr('feeds.title')}</h2>
      <p className="ls-field-hint">{tr('feeds.hint')}</p>
      <label className="ls-field">
        <span className="ls-field-label">{tr('feeds.origins')}</span>
        <textarea
          rows={3}
          value={text}
          placeholder="https://www.example.com"
          spellCheck={false}
          autoCapitalize="off"
          onChange={(e) => setText(e.target.value)}
        />
        <span className="ls-field-hint">{tr('feeds.originsHint')}</span>
      </label>
      <StatusLine status={status} />
      <div className="ls-settings-actions">
        <button type="submit" className="ls-button ls-button--primary" disabled={busy}>
          {tr('feeds.save')}
        </button>
      </div>

      <div className="ls-settings-grid">
        <label className="ls-field">
          <span className="ls-field-label">{tr('feeds.limit')}</span>
          <input
            type="number"
            min={1}
            max={50}
            value={limit}
            onChange={(e) =>
              setLimit(Math.min(50, Math.max(1, Math.round(Number(e.target.value)) || 1)))
            }
          />
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{tr('feeds.category')}</span>
          <select value={category} onChange={(e) => setCategory(e.target.value)}>
            <option value="">{tr('feeds.allCategories')}</option>
            {categories.map((c) => (
              <option key={c.slug} value={c.slug}>
                {c.names[lang] || c.names.en || c.slug}
              </option>
            ))}
          </select>
        </label>
      </div>
      <p className="ls-field-hint">{tr('feeds.choiceHint')}</p>

      <div className="ls-field">
        <span className="ls-field-label">{tr('feeds.embed')}</span>
        <CopyBox text={snippet} label={tr('feeds.embed')} lang={lang} block />
        <span className="ls-field-hint">
          {listed ? tr('feeds.embedHint') : tr('feeds.embedNeedsOrigin')}
        </span>
      </div>
      <div className="ls-field">
        <span className="ls-field-label">{tr('feeds.atom')}</span>
        <CopyBox text={urls.atom} label={tr('feeds.atom')} lang={lang} />
        <span className="ls-field-hint">{tr('feeds.atomHint')}</span>
      </div>
      <div className="ls-field">
        <span className="ls-field-label">{tr('feeds.json')}</span>
        <CopyBox text={urls.json} label={tr('feeds.json')} lang={lang} />
        <span className="ls-field-hint">
          {publicUrlSet ? tr('feeds.jsonHint') : tr('feeds.jsonRelative')}
        </span>
      </div>
    </form>
  );
}
