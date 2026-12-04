import { describe, expect, it } from 'vitest';

import { all, dragRange, EMPTY, extend, moveBefore, toggle } from './selection';

const order = ['a', 'b', 'c', 'd', 'e'];
const ids = (s: { ids: ReadonlySet<string> }) => [...s.ids].sort().join('');

describe('selection', () => {
  it('toggles with a click and extends with Shift', () => {
    const one = toggle(EMPTY, 'b');
    expect(ids(one)).toBe('b');
    expect(ids(extend(one, 'd', order))).toBe('bcd');
    expect(ids(extend(toggle(EMPTY, 'd'), 'a', order))).toBe('abcd');
    expect(ids(toggle(one, 'b'))).toBe('');
  });

  it('selects all, and ranges dragged across', () => {
    expect(ids(all(order))).toBe('abcde');
    expect(ids(dragRange(toggle(EMPTY, 'a'), 'c', 'e', order))).toBe('acde');
  });

  it('moves the selection before a photo, keeping its order', () => {
    expect(moveBefore(order, new Set(['d', 'b']), 'a')).toEqual(['b', 'd', 'a', 'c', 'e']);
    expect(moveBefore(order, new Set(['a']), 'e')).toEqual(['b', 'c', 'd', 'a', 'e']);
  });
});
