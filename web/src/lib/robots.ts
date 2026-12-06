// robots.txt and sitemap.xml as text, for the routes that serve them.

/** Crawlers that collect pages for AI models rather than for search. */
export const AI_CRAWLERS = [
  'GPTBot',
  'ChatGPT-User',
  'OAI-SearchBot',
  'Google-Extended',
  'Applebot-Extended',
  'CCBot',
  'ClaudeBot',
  'Claude-Web',
  'anthropic-ai',
  'PerplexityBot',
  'Bytespider',
  'Meta-ExternalAgent',
  'Amazonbot',
  'cohere-ai',
  'Diffbot',
  'ImagesiftBot',
  'Omgilibot',
  'Timpibot',
];

export function robots(origin: string, blockAi: boolean): string {
  const lines: string[] = [];
  if (blockAi) {
    for (const agent of AI_CRAWLERS) lines.push(`User-agent: ${agent}`);
    lines.push('Disallow: /', '');
  }
  lines.push(
    'User-agent: *',
    'Disallow: /settings/',
    'Disallow: /api/',
    'Disallow: /search',
    '',
    `Sitemap: ${origin}/sitemap.xml`,
    '',
  );
  return lines.join('\n');
}

const escape = (text: string) => text.replace(/[<>&'"]/g, (c) => `&#${c.charCodeAt(0)};`);

export function sitemap(
  origin: string,
  overview: boolean,
  albums: { slug: string; updated_at: string }[],
): string {
  const urls = [
    ...(overview ? [`  <url><loc>${escape(`${origin}/`)}</loc></url>`] : []),
    ...albums.map(
      (a) =>
        `  <url><loc>${escape(`${origin}/a/${a.slug}`)}</loc><lastmod>${escape(a.updated_at)}</lastmod></url>`,
    ),
  ];
  return [
    '<?xml version="1.0" encoding="UTF-8"?>',
    '<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">',
    ...urls,
    '</urlset>',
    '',
  ].join('\n');
}
