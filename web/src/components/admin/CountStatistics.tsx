// Visits in the Status section (#102): views, downloads and shares of the
// last 30 days as a daily bar chart, the totals, and the most viewed albums
// and photos. One counter at a time; a table gives screen readers the same
// numbers.
import { useState } from 'react';

import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { Thumb } from './Thumb';

type Data = components['schemas']['CountStatistics'];
type Counter = 'views' | 'downloads' | 'shares';

const COUNTERS: Counter[] = ['views', 'downloads', 'shares'];

interface Props {
  lang: Language;
  data: Data;
}

/** The chart's drawing size; it scales with its box. */
const WIDTH = 600;
const HEIGHT = 160;
const GAP = 2;

export function CountStatistics({ lang, data }: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [counter, setCounter] = useState<Counter>('views');
  const number = new Intl.NumberFormat(lang);
  const day = new Intl.DateTimeFormat(lang, { day: 'numeric', month: 'short', timeZone: 'UTC' });
  const label = (d: string) => day.format(new Date(`${d}T00:00:00Z`));
  const values = data.days.map((d) => d[counter]);
  const max = Math.max(1, ...values);
  const slot = WIDTH / Math.max(1, data.days.length);
  const empty =
    data.totals.all_time.views + data.totals.all_time.downloads + data.totals.all_time.shares === 0;

  return (
    <section className="ls-card ls-overview-card ls-counts" aria-labelledby="overview-counts">
      <h2 id="overview-counts">{tr('counts.title')}</h2>
      <dl className="ls-overview-stats">
        {COUNTERS.map((c) => (
          <div key={c} className="ls-overview-stat">
            <dt>{tr(`counts.${c}` as MessageKey)}</dt>
            <dd>{number.format(data.totals.last_30_days[c])}</dd>
            <dd className="ls-field-hint">
              {tr('counts.allTime', { count: number.format(data.totals.all_time[c]) })}
            </dd>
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
          <figure className="ls-count-chart">
            <svg
              viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
              preserveAspectRatio="none"
              role="img"
              aria-label={tr('counts.chart', { counter: tr(`counts.${counter}` as MessageKey) })}
            >
              <line
                className="ls-count-chart-base"
                x1={0}
                x2={WIDTH}
                y1={HEIGHT - 0.5}
                y2={HEIGHT - 0.5}
              />
              {data.days.map((d, i) => {
                const value = d[counter];
                const h = value === 0 ? 0 : Math.max(2, (value / max) * (HEIGHT - 4));
                const x = i * slot + GAP / 2;
                const w = Math.max(1, slot - GAP);
                const r = Math.min(4, w / 2, h);
                const top = HEIGHT - h;
                return (
                  <g key={d.day}>
                    {/* The whole column answers hover, not only the bar. */}
                    <rect
                      className="ls-count-chart-hit"
                      x={i * slot}
                      y={0}
                      width={slot}
                      height={HEIGHT}
                    >
                      <title>{`${label(d.day)}: ${number.format(value)}`}</title>
                    </rect>
                    {h > 0 && (
                      <path
                        className="ls-count-chart-bar"
                        d={`M${x},${HEIGHT} V${top + r} Q${x},${top} ${x + r},${top} H${x + w - r} Q${x + w},${top} ${x + w},${top + r} V${HEIGHT} Z`}
                      />
                    )}
                  </g>
                );
              })}
            </svg>
            <figcaption className="ls-count-chart-axis ls-meta">
              <span>{label(data.days[0]?.day ?? '')}</span>
              <span>{tr('counts.max', { count: number.format(max) })}</span>
              <span>{label(data.days[data.days.length - 1]?.day ?? '')}</span>
            </figcaption>
          </figure>
          <table className="ls-visually-hidden">
            <caption>
              {tr('counts.chart', { counter: tr(`counts.${counter}` as MessageKey) })}
            </caption>
            <tbody>
              {data.days.map((d) => (
                <tr key={d.day}>
                  <th scope="row">{label(d.day)}</th>
                  <td>{d[counter]}</td>
                </tr>
              ))}
            </tbody>
          </table>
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
                      <span className="ls-meta">
                        {tr('counts.viewsShort', { count: number.format(a.views) })}
                      </span>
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
                      <span className="ls-meta">
                        {tr('counts.viewsShort', { count: number.format(p.views) })}
                      </span>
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
