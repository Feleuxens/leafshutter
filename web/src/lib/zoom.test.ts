import { describe, expect, it } from 'vitest';

import { clamp, fit, zoomAt } from './zoom';

const image = { width: 8000, height: 4000 };
const frame = { width: 1000, height: 800 };

describe('zoom', () => {
  it('fits the image and centres it', () => {
    expect(fit(image, frame)).toEqual({ scale: 0.125, x: 0, y: 150 });
    expect(fit({ width: 100, height: 100 }, frame).scale).toBe(1);
  });

  it('keeps the point under the cursor in place', () => {
    const start = fit(image, frame);
    const zoomed = zoomAt(start, 2, { x: 500, y: 400 }, image, frame);
    expect(zoomed.scale).toBe(0.25);
    // The image point under (500, 400) is still there.
    const before = (500 - start.x) / start.scale;
    const after = (500 - zoomed.x) / zoomed.scale;
    expect(after).toBeCloseTo(before);
  });

  it('stays between fit and 4× and never leaves the frame empty', () => {
    const start = fit(image, frame);
    expect(zoomAt(start, 0.1, { x: 0, y: 0 }, image, frame).scale).toBe(start.scale);
    expect(zoomAt(start, 1000, { x: 0, y: 0 }, image, frame).scale).toBe(4);
    const panned = clamp({ scale: 1, x: 500, y: 500 }, image, frame);
    expect(panned).toEqual({ scale: 1, x: 0, y: 0 });
  });
});
