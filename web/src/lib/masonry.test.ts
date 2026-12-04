import { describe, expect, it } from 'vitest';

import { masonryStyle, MASONRY_COLUMNS, placeMasonry, spanFor } from './masonry';

describe('masonry', () => {
  it('spans rows in proportion to the height', () => {
    expect(spanFor(1)).toBe(100);
    expect(spanFor(1.5)).toBe(67);
    expect(spanFor(2 / 3)).toBe(150);
    expect(spanFor(0)).toBe(100);
    expect(spanFor(Number.NaN)).toBe(100);
    expect(spanFor(100)).toBe(10);
    expect(spanFor(0.01)).toBe(400);
  });

  it('fills the shortest column, leftmost first, in album order', () => {
    // Portrait, landscape, landscape, square.
    const placed = placeMasonry([2 / 3, 1.5, 1.5, 1], 2);
    expect(placed).toEqual([
      { column: 1, row: 1, span: 150 },
      { column: 2, row: 1, span: 67 },
      { column: 2, row: 68, span: 67 },
      { column: 2, row: 135, span: 100 },
    ]);
  });

  it('never moves a photo when more are added at the end', () => {
    const ratios = [1.5, 0.75, 1, 1.33, 0.66, 2, 1, 1.5];
    for (const columns of MASONRY_COLUMNS) {
      const first = placeMasonry(ratios.slice(0, 5), columns);
      const all = placeMasonry(ratios, columns);
      expect(all.slice(0, 5)).toEqual(first);
    }
  });

  it('gives every photo a place for every column count', () => {
    const ratios = [1, 2, 0.5];
    const placements = MASONRY_COLUMNS.map((c) => placeMasonry(ratios, c));
    expect(masonryStyle(placements, 2)).toEqual({
      '--c2': 2,
      '--r2': 51,
      '--s2': 200,
      '--c3': 3,
      '--r3': 1,
      '--s3': 200,
      '--c4': 3,
      '--r4': 1,
      '--s4': 200,
    });
  });
});
