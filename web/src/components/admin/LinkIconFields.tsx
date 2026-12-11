// Choosing a link's icon and whether it shows only the icon: for header and
// footer links in Settings → Site and for links on a profile. The icon
// follows the address until someone picks another one (see `followIcon`).
import { t, type Language } from '../../i18n';
import { LINK_ICON_ORDER, LINK_ICONS, type LinkIconName } from '../../lib/link-icons';
import { LinkIconView } from '../ui/LinkIconView';

interface Props {
  lang: Language;
  icon: LinkIconName | null | undefined;
  iconOnly: boolean | undefined;
  onChange: (icon: LinkIconName | undefined, iconOnly: boolean) => void;
}

export function LinkIconFields({ lang, icon, iconOnly, onChange }: Props) {
  const name = (n: LinkIconName) => {
    const drawing = LINK_ICONS[n];
    return drawing.kind === 'line' ? t(lang, drawing.name) : drawing.name;
  };
  return (
    <div className="ls-link-options">
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'links.icon')}</span>
        <span className="ls-link-icon-pick">
          <span className="ls-link-icon-preview" aria-hidden="true">
            {icon && <LinkIconView name={icon} />}
          </span>
          <select
            value={icon ?? ''}
            onChange={(e) => {
              const next = (e.target.value || undefined) as LinkIconName | undefined;
              onChange(next, Boolean(next && iconOnly));
            }}
          >
            <option value="">{t(lang, 'links.noIcon')}</option>
            {LINK_ICON_ORDER.map((n) => (
              <option key={n} value={n}>
                {name(n)}
              </option>
            ))}
          </select>
        </span>
      </label>
      <label className="ls-field">
        <span className="ls-field-label">{t(lang, 'links.show')}</span>
        <select
          value={icon && iconOnly ? 'icon' : 'both'}
          disabled={!icon}
          onChange={(e) => onChange(icon ?? undefined, e.target.value === 'icon')}
        >
          <option value="both">{t(lang, 'links.showBoth')}</option>
          <option value="icon">{t(lang, 'links.showIconOnly')}</option>
        </select>
        {icon && iconOnly && <span className="ls-field-hint">{t(lang, 'links.iconOnlyHint')}</span>}
      </label>
    </div>
  );
}
