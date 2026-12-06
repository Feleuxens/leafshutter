// Checkboxes for metadata: which fields visitors see (site default and
// album settings), and which groups to remove from originals (privacy
// settings, uploader, bulk editing).
import {
  FIELDS,
  REMOVALS,
  SENSITIVE,
  normalizedRemovals,
  toggled,
  type Field,
  type Removal,
} from '../../admin/metadata';
import { t, type Language, type MessageKey } from '../../i18n';

interface FieldProps {
  lang: Language;
  label: string;
  value: readonly Field[];
  onChange: (value: Field[]) => void;
  disabled?: boolean;
}

/** Which fields visitors see. Sensitive fields say why they are. */
export function FieldChoices({ lang, label, value, onChange, disabled }: FieldProps) {
  const tr = (key: MessageKey) => t(lang, key);
  return (
    <fieldset className="ls-check-grid" disabled={disabled}>
      <legend className="ls-field-label">{label}</legend>
      {FIELDS.map((field) => (
        <label key={field} className="ls-check">
          <input
            type="checkbox"
            checked={value.includes(field)}
            onChange={(e) => onChange(toggled(FIELDS, value, field, e.target.checked))}
          />
          <span>
            {tr(`metadata.field.${field}`)}
            {SENSITIVE.has(field) && (
              <small className="ls-field-hint ls-sensitive">
                {tr(`metadata.sensitive.${field}` as MessageKey)}
              </small>
            )}
          </span>
        </label>
      ))}
    </fieldset>
  );
}

interface RemovalProps {
  lang: Language;
  label: string;
  value: readonly Removal[];
  onChange: (value: Removal[]) => void;
  disabled?: boolean;
}

/** Which groups to remove. "Everything" includes the others. */
export function RemovalChoices({ lang, label, value, onChange, disabled }: RemovalProps) {
  const tr = (key: MessageKey) => t(lang, key);
  const everything = value.includes('everything');
  return (
    <fieldset className="ls-check-grid ls-check-grid--single" disabled={disabled}>
      <legend className="ls-field-label">{label}</legend>
      {REMOVALS.map((group) => (
        <label key={group} className="ls-check">
          <input
            type="checkbox"
            checked={everything || value.includes(group)}
            disabled={everything && group !== 'everything'}
            onChange={(e) =>
              onChange(normalizedRemovals(toggled(REMOVALS, value, group, e.target.checked)))
            }
          />
          <span>{tr(`metadata.remove.${group}`)}</span>
        </label>
      ))}
    </fieldset>
  );
}
