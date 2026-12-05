// Messages the server shows people: a stable code, the values in the
// message, and the English text. Shown in the visitor's language when the
// code has a translation, otherwise as the server wrote it.
import { messages, t, type Language, type MessageKey } from '../i18n';

export interface Notice {
  code?: string;
  message: string;
  params?: Record<string, string>;
}

export function noticeText(lang: Language, notice: Notice): string {
  const params = notice.params ?? {};
  // A `kind` value picks a variant, such as `notice.too_large.video`.
  const keys = [`notice.${notice.code}.${params.kind}`, `notice.${notice.code}`];
  const key = notice.code ? keys.find((k) => k in messages[lang]) : undefined;
  return key ? t(lang, key as MessageKey, params) : notice.message;
}

/** The notice in an error body (`{error, message, params}`) or plain text. */
export function noticeFrom(body: string | undefined): Notice | undefined {
  if (!body) return undefined;
  try {
    const parsed: unknown = JSON.parse(body);
    if (parsed && typeof parsed === 'object') {
      const { error, code, message, reason, params } = parsed as Record<string, unknown>;
      const text = typeof message === 'string' && message ? message : reason;
      if (typeof text === 'string' && text) {
        return {
          code: typeof code === 'string' ? code : typeof error === 'string' ? error : undefined,
          message: text,
          params: params && typeof params === 'object' ? (params as Record<string, string>) : {},
        };
      }
    }
  } catch {
    // Plain text.
  }
  const text = body.trim();
  return text && text.length < 300 ? { message: text } : undefined;
}
