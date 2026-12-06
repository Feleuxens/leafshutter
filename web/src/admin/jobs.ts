// Names of background jobs for the admin area.
import { t, type Language, type MessageKey } from '../i18n';

const KINDS = [
  'process_media',
  'encode_video',
  'import_check',
  'import_copy',
  'process_avatar',
  'process_branding',
  'send_email',
  'prepare_download',
  'refresh_tags',
  'remove_metadata',
  'regenerate_media',
  'build_archive',
];

/** A job kind in words, or its key when there is no translation. */
export function jobKindLabel(lang: Language, kind: string): string {
  return KINDS.includes(kind) ? t(lang, `overview.kind.${kind}` as MessageKey) : kind;
}
