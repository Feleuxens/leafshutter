// The site's statistics below the visits: other pages, the bot check, devices
// and search engines, each with totals and one number at a time as a chart;
// then where visitors came from.
import { useState } from 'react';

import {
  changeText,
  GROUPS,
  type Group,
  type SiteKind,
  type Statistics,
} from '../../admin/statistics';
import { t, type Language, type MessageKey } from '../../i18n';
import { CountChart } from './CountChart';

interface Props {
  lang: Language;
  data: Statistics;
}

export function SiteStatistics({ lang, data }: Props) {
  return (
    <>
      {(Object.keys(GROUPS) as Group[]).map((group) => (
        <GroupCard key={group} lang={lang} data={data} group={group} />
      ))}
      <Sources lang={lang} data={data} />
    </>
  );
}

function GroupCard({ lang, data, group }: Props & { group: Group }) {
  const tr = (key: MessageKey, values?: Record<string, string>) => t(lang, key, values);
  const kinds: readonly SiteKind[] = GROUPS[group];
  const number = new Intl.NumberFormat(lang);
  const series = data.site.filter((s) => kinds.includes(s.kind));
  // For the bot check, solved ones say most; elsewhere, the largest number.
  const [chosen, setChosen] = useState<SiteKind>(() =>
    group === 'check'
      ? 'check_solved'
      : series.reduce((most, s) => (s.total > most.total ? s : most)).kind,
  );
  const shown = series.find((s) => s.kind === chosen);
  const empty = series.every((s) => s.total === 0);
  const id = `statistics-${group}`;
  return (
    <section className="ls-card ls-overview-card ls-counts" aria-labelledby={id}>
      <h2 id={id}>{tr(`counts.${group}.title`)}</h2>
      {group === 'check' && !data.bot_check && (
        <p className="ls-field-hint">
          {tr('counts.check.off')} <a href="/settings/privacy">{tr('admin.nav.privacy')}</a>
        </p>
      )}
      {empty ? (
        <p className="ls-field-hint">{tr('counts.nothing')}</p>
      ) : (
        <>
          <dl className="ls-overview-stats">
            {series.map((s) => (
              <div key={s.kind} className="ls-overview-stat">
                <dt>{tr(`counts.${s.kind}`)}</dt>
                <dd>{number.format(s.total)}</dd>
                {s.previous != null && (
                  <dd className="ls-field-hint">
                    {changeText(lang, data.period, s.total, s.previous)}
                  </dd>
                )}
              </div>
            ))}
          </dl>
          <div className="ls-segmented" role="radiogroup" aria-label={tr('counts.counter')}>
            {series.map((s) => (
              <label key={s.kind}>
                <input
                  type="radio"
                  name={id}
                  checked={chosen === s.kind}
                  onChange={() => setChosen(s.kind)}
                />
                <span>{tr(`counts.${s.kind}`)}</span>
              </label>
            ))}
          </div>
          {shown && (
            <CountChart
              lang={lang}
              counter={tr(`counts.${shown.kind}`)}
              step={data.step}
              starts={data.starts}
              values={shown.points}
            />
          )}
        </>
      )}
      <p className="ls-field-hint">{tr(`counts.${group}.hint`)}</p>
    </section>
  );
}

function Sources({ lang, data }: Props) {
  const tr = (key: MessageKey) => t(lang, key);
  const number = new Intl.NumberFormat(lang);
  return (
    <section className="ls-card ls-overview-card ls-counts" aria-labelledby="statistics-sources">
      <h2 id="statistics-sources">{tr('counts.sources.title')}</h2>
      {!data.counts_sources && (
        <p className="ls-field-hint">
          {tr('counts.sources.off')} <a href="/settings/privacy">{tr('admin.nav.privacy')}</a>
        </p>
      )}
      {data.sources.length > 0 ? (
        <ol className="ls-count-top" role="list">
          {data.sources.map((s) => (
            <li key={s.source ?? ''}>
              {/* Text, not a link: anyone can send an address here. */}
              <span className="ls-count-source">{s.source ?? tr('counts.sources.other')}</span>
              <span className="ls-meta">{number.format(s.count)}</span>
            </li>
          ))}
        </ol>
      ) : (
        data.counts_sources && <p className="ls-field-hint">{tr('counts.nothing')}</p>
      )}
      {(data.counts_sources || data.sources.length > 0) && (
        <p className="ls-field-hint">{tr('counts.sources.hint')}</p>
      )}
    </section>
  );
}
