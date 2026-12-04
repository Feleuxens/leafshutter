import { describe, expect, it } from 'vitest';

import { pageFrom, pageLinks } from './pages';

const show = (current: number, last: number) =>
  pageLinks(current, last)
    .map((l) => ('gap' in l ? '…' : l.page))
    .join(' ');

describe('page numbers', () => {
  it('shows the ends and the neighbours, with gaps', () => {
    expect(show(1, 1)).toBe('');
    expect(show(1, 3)).toBe('1 2 3');
    expect(show(5, 10)).toBe('1 … 4 5 6 … 10');
    expect(show(10, 10)).toBe('1 … 9 10');
  });

  it('reads the page from the address', () => {
    expect(pageFrom(new URL('http://x/?page=3'))).toBe(3);
    expect(pageFrom(new URL('http://x/?page=-1'))).toBe(1);
    expect(pageFrom(new URL('http://x/?page=abc'))).toBe(1);
  });
});
