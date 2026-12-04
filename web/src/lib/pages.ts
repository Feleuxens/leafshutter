// Page numbers for the "pages" layout: which numbers to show around the
// current one, with gaps.
export type PageLink = { page: number } | { gap: true };

export function pageLinks(current: number, last: number): PageLink[] {
  if (last <= 1) return [];
  const wanted = new Set(
    [1, last, current - 1, current, current + 1].filter((p) => p >= 1 && p <= last),
  );
  const sorted = [...wanted].sort((a, b) => a - b);
  const links: PageLink[] = [];
  sorted.forEach((page, i) => {
    if (i > 0 && page - sorted[i - 1] > 1) links.push({ gap: true });
    links.push({ page });
  });
  return links;
}

/** The page asked for in `?page=N`, at least 1. */
export function pageFrom(url: URL, max = 10_000): number {
  const n = Number.parseInt(url.searchParams.get('page') ?? '1', 10);
  return Math.min(Math.max(Number.isFinite(n) ? n : 1, 1), max);
}
