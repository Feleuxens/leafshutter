// A bar chart of one counter over the period, one bar per day or month, with
// a table that gives screen readers the same numbers.
import { t, type Language } from '../../i18n';

interface Props {
  lang: Language;
  /** What is counted, for the chart's name. */
  counter: string;
  step: 'day' | 'month';
  /** The first day of each bar, `YYYY-MM-DD`. */
  starts: string[];
  values: number[];
}

/** The chart's drawing size; it scales with its box. */
const WIDTH = 600;
const HEIGHT = 160;
const GAP = 2;

export function CountChart({ lang, counter, step, starts, values }: Props) {
  const number = new Intl.NumberFormat(lang);
  const date = new Intl.DateTimeFormat(lang, {
    ...(step === 'day' ? { day: 'numeric', month: 'short' } : { month: 'short', year: 'numeric' }),
    timeZone: 'UTC',
  });
  const label = (d: string | undefined) => (d ? date.format(new Date(`${d}T00:00:00Z`)) : '');
  const name = t(lang, step === 'day' ? 'counts.chart.day' : 'counts.chart.month', { counter });
  const max = Math.max(1, ...values);
  const slot = WIDTH / Math.max(1, values.length);
  return (
    <>
      <figure className="ls-count-chart">
        <svg
          viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
          preserveAspectRatio="none"
          role="img"
          aria-label={name}
        >
          <line
            className="ls-count-chart-base"
            x1={0}
            x2={WIDTH}
            y1={HEIGHT - 0.5}
            y2={HEIGHT - 0.5}
          />
          {starts.map((start, i) => {
            const value = values[i] ?? 0;
            const h = value === 0 ? 0 : Math.max(2, (value / max) * (HEIGHT - 4));
            const x = i * slot + GAP / 2;
            const w = Math.max(1, slot - GAP);
            const r = Math.min(4, w / 2, h);
            const top = HEIGHT - h;
            return (
              <g key={start}>
                {/* The whole column answers hover, not only the bar. */}
                <rect
                  className="ls-count-chart-hit"
                  x={i * slot}
                  y={0}
                  width={slot}
                  height={HEIGHT}
                >
                  <title>{`${label(start)}: ${number.format(value)}`}</title>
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
          <span>{label(starts[0])}</span>
          <span>{t(lang, 'counts.max', { count: number.format(Math.max(0, ...values)) })}</span>
          <span>{label(starts[starts.length - 1])}</span>
        </figcaption>
      </figure>
      <table className="ls-visually-hidden">
        <caption>{name}</caption>
        <tbody>
          {starts.map((start, i) => (
            <tr key={start}>
              <th scope="row">{label(start)}</th>
              <td>{values[i] ?? 0}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}
