// Masonry placement for album pages. Columns are equally wide, and the grid's
// row height is a hundredth of a column's width, so a photo spans
// 100 / aspect ratio rows whatever the screen size. Each photo goes, in album
// order, to the column that is shortest so far. The server and the browser
// compute the same placement, so nothing moves while the page loads or when
// more photos arrive at the end.

/** The column counts the grid switches between, by its width (public.css). */
export const MASONRY_COLUMNS = [2, 3, 4] as const;

export interface Placement {
  /** Column, from 1. */
  column: number;
  /** First grid row, from 1. */
  row: number;
  /** Rows spanned. */
  span: number;
}

/** Rows a photo of this aspect ratio (width / height) spans. */
export function spanFor(ratio: number): number {
  const safe = Number.isFinite(ratio) && ratio > 0 ? ratio : 1;
  // Very wide or tall photos are kept within reason: 10:1 to 1:4.
  return Math.round(100 / Math.min(10, Math.max(0.25, safe)));
}

/** Places photos (by aspect ratio, in album order) into `columns` columns. */
export function placeMasonry(ratios: number[], columns: number): Placement[] {
  const heights = Array.from({ length: Math.max(1, columns) }, () => 0);
  return ratios.map((ratio) => {
    const span = spanFor(ratio);
    // The shortest column; the leftmost one when several are equally short.
    let column = 0;
    for (let i = 1; i < heights.length; i++) if (heights[i] < heights[column]) column = i;
    const row = heights[column] + 1;
    heights[column] += span;
    return { column: column + 1, row, span };
  });
}

/** CSS custom properties for one photo: its place for every column count. */
export function masonryStyle(placements: Placement[][], index: number): Record<string, number> {
  const style: Record<string, number> = {};
  MASONRY_COLUMNS.forEach((count, i) => {
    const p = placements[i][index];
    style[`--c${count}`] = p.column;
    style[`--r${count}`] = p.row;
    style[`--s${count}`] = p.span;
  });
  return style;
}
