// Album page URLs: /a/{slug} or /a/{slug}~{secret}.
export function parseAlbumParam(
  param: string | undefined,
): { slug: string; secret?: string } | undefined {
  if (!param) return undefined;
  const at = param.indexOf('~');
  const slug = at === -1 ? param : param.slice(0, at);
  const secret = at === -1 ? undefined : param.slice(at + 1);
  if (!/^[a-z0-9][a-z0-9-]{0,79}$/.test(slug)) return undefined;
  if (secret !== undefined && !/^[0-9A-Za-z]{22}$/.test(secret)) return undefined;
  return { slug, secret };
}
