// Markdown of editable pages (#83), rendered on the server. Raw HTML in the
// text is shown as text, never as markup; links are http(s), mailto, tel or
// paths on this site. The page's title is its only <h1>, so headings in the
// text start at <h2>.
import MarkdownIt from 'markdown-it';

const md = new MarkdownIt({ html: false, linkify: true, typographer: false });

const SAFE_LINK = /^(https?:|mailto:|tel:|\/(?!\/)|#)/i;
const builtInValidate = md.validateLink.bind(md);
md.validateLink = (url: string) => builtInValidate(url) && SAFE_LINK.test(url.trim());

md.renderer.rules.heading_open = (tokens, idx, options, _env, self) => {
  const token = tokens[idx];
  const level = Math.min(6, Number(token.tag.slice(1)) + 1);
  token.tag = `h${level}`;
  return self.renderToken(tokens, idx, options);
};
md.renderer.rules.heading_close = (tokens, idx, options, _env, self) => {
  const open = tokens.slice(0, idx).findLast((t) => t.type === 'heading_open');
  tokens[idx].tag = open?.tag ?? tokens[idx].tag;
  return self.renderToken(tokens, idx, options);
};

// Links to other sites don't pass on the visitor's page or ranking.
md.renderer.rules.link_open = (tokens, idx, options, _env, self) => {
  const href = String(tokens[idx].attrGet('href') ?? '');
  if (/^https?:/i.test(href)) tokens[idx].attrSet('rel', 'nofollow noopener noreferrer');
  return self.renderToken(tokens, idx, options);
};

/** The HTML for a page's Markdown. */
export function renderMarkdown(text: string): string {
  return md.render(text);
}

/** The text in `language`, else in the site's language, else any. */
export function inLanguage(
  texts: Record<string, string>,
  language: string,
  siteLanguage: string,
): string {
  return texts[language] ?? texts[siteLanguage] ?? Object.values(texts)[0] ?? '';
}

const ENTITIES: Record<string, string> = {
  '&amp;': '&',
  '&lt;': '<',
  '&gt;': '>',
  '&quot;': '"',
  '&#39;': "'",
};

/** The text of a page's Markdown without its markup, for link previews. */
export function markdownText(text: string): string {
  return md
    .render(text)
    .replace(/<[^>]*>/g, ' ')
    .replace(/&(amp|lt|gt|quot|#39);/g, (e) => ENTITIES[e] ?? e)
    .replace(/\s+/g, ' ')
    .trim();
}
