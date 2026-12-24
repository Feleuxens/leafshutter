// Visits in the Status section (#102): views, downloads and shares over the
// chosen period as a bar chart, the totals, and the most viewed albums and
// photos. One counter at a time.
import { useState } from 'react';

import type { components } from '../../api/schema';
import { t, tCount, type Language, type MessageKey } from '../../i18n';
import { changeText } from '../../admin/statistics';
import { CountChart } from './CountChart';
import { Thumb } from './Thumb';

type Data = components['schemas']['CountStatistics'];
type Counter = 'views' | 'downloads' | 'shares';

const COUNTERS: Counter[] = ['views', 'downloads', 'shares'];

interface Props {
  lang: Language;
  data: Data;
}

export function CountStatistics({ lang, data }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [counter, setCounter] = useState<Counter>('views');
  const number = new Intl.NumberFormat(lang);
  const empty =
    data.totals.all_time.views + data.totals.all_time.downloads + data.totals.all_time.shares === 0;

  return (
    <section className="ls-card ls-overview-card ls-counts" aria-labelledby="overview-counts">
      <h2 id="overview-counts">{tr('counts.title')}</h2>
      <dl className="ls-overview-stats">
        {COUNTERS.map((c) => (
          <div key={c} className="ls-overview-stat">
            <dt>{tr(`counts.${c}` as MessageKey)}</dt>
            <dd>{number.format(data.totals.period[c])}</dd>
            {data.totals.previous && (
              <dd className="ls-field-hint">
                {changeText(lang, data.period, data.totals.period[c], data.totals.previous[c])}
              </dd>
            )}
            {data.period !== 'all' && (
              <dd className="ls-field-hint">
                {tr('counts.allTime', { count: number.format(data.totals.all_time[c]) })}
              </dd>
            )}
          </div>
        ))}
      </dl>
      {empty ? (
        <p className="ls-field-hint">{tr('counts.none')}</p>
      ) : (
        <>
          <div className="ls-segmented" role="radiogroup" aria-label={tr('counts.counter')}>
            {COUNTERS.map((c) => (
              <label key={c}>
                <input
                  type="radio"
                  name="counter"
                  checked={counter === c}
                  onChange={() => setCounter(c)}
                />
                <span>{tr(`counts.${c}` as MessageKey)}</span>
              </label>
            ))}
          </div>
          <CountChart
            lang={lang}
            counter={tr(`counts.${counter}` as MessageKey)}
            step={data.step}
            starts={data.starts}
            values={data.points.map((p) => p[counter])}
          />
          <div className="ls-count-tops">
            <div>
              <h3>{tr('counts.topAlbums')}</h3>
              {data.top_albums.length === 0 ? (
                <p className="ls-field-hint">{tr('counts.noneYet')}</p>
              ) : (
                <ol className="ls-count-top" role="list">
                  {data.top_albums.map((a) => (
                    <li key={a.id}>
                      <a href={`/settings/albums/${a.id}`}>{a.title}</a>
                      <span className="ls-meta">{tCount(lang, 'count.views', a.views)}</span>
                    </li>
                  ))}
                </ol>
              )}
            </div>
            <div>
              <h3>{tr('counts.topPhotos')}</h3>
              {data.top_photos.length === 0 ? (
                <p className="ls-field-hint">{tr('counts.noneYet')}</p>
              ) : (
                <ol className="ls-count-top" role="list">
                  {data.top_photos.map((p) => (
                    <li key={p.id}>
                      <span className="ls-count-photo">
                        {p.image && (
                          <Thumb image={p.image} sizes="2.5rem" className="ls-count-thumb" />
                        )}
                        <a href={`/settings/albums/${p.album}`}>{p.name || p.id}</a>
                      </span>
                      <span className="ls-meta">{tCount(lang, 'count.views', p.views)}</span>
                    </li>
                  ))}
                </ol>
              )}
            </div>
          </div>
          <p className="ls-field-hint">{tr('counts.hint')}</p>
        </>
      )}
    </section>
  );
}
