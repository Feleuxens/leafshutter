import { describe, expect, it } from 'vitest';

import {
  listPage,
  neighboursIn,
  parsePlace,
  placeQuery,
  windowAround,
  type ListItem,
} from './lists';

const item = (id: string, album = 'race'): ListItem =>
  ({ id, album, kind: 'image', title: id, image: null }) as unknown as ListItem;

describe('placeQuery and parsePlace', () => {
  it('round-trip each kind of list', () => {
    for (const list of [
      { kind: 'search', q: 'Turm Linde & co' },
      { kind: 'category', slug: 'running' },
      { kind: 'tag', slug: 'zieleinlauf' },
    ] as const) {
      const params = new URLSearchParams(placeQuery(list, 7).slice(1));
      expect(parsePlace(params)).toEqual({ list, index: 7 });
    }
  });

  it('ignore what is missing, mixed or out of range', () => {
    const parse = (q: string) => parsePlace(new URLSearchParams(q));
    expect(parse('')).toBeUndefined();
    expect(parse('search=a')).toBeUndefined();
    expect(parse('i=3')).toBeUndefined();
    expect(parse('search=a&tag=b&i=3')).toBeUndefined();
    expect(parse('search=%20&i=3')).toBeUndefined();
    expect(parse('tag=&i=3')).toBeUndefined();
    expect(parse('search=a&i=-1')).toBeUndefined();
    expect(parse('search=a&i=1e3')).toBeUndefined();
    expect(parse('search=a&i=99999999')).toBeUndefined();
  });
});

describe('listPage', () => {
  it('links back to the list on this site', () => {
    expect(listPage({ kind: 'search', q: 'Turm Linde' })).toBe('/search?q=Turm+Linde');
    expect(listPage({ kind: 'search', q: '//evil.example' })).toBe('/search?q=%2F%2Fevil.example');
    expect(listPage({ kind: 'category', slug: 'running' })).toBe('/c/running');
    expect(listPage({ kind: 'tag', slug: '../admin' })).toBe('/t/..%2Fadmin');
  });
});

describe('neighboursIn', () => {
  const list = ['a', 'b', 'c', 'd', 'e', 'f', 'g'].map((id) => item(id));

  it('finds the photo where the link says, with both neighbours', () => {
    const span = windowAround(3);
    const items = list.slice(span.offset, span.offset + span.limit);
    expect(neighboursIn(items, span.offset, 7, 3, 'race', 'd')).toEqual({
      previous: list[2],
      next: list[4],
      index: 3,
      total: 7,
    });
  });

  it('finds the photo one place off, still with both neighbours', () => {
    const span = windowAround(3);
    const items = list.slice(span.offset, span.offset + span.limit);
    expect(neighboursIn(items, span.offset, 7, 3, 'race', 'c')).toMatchObject({
      previous: list[1],
      next: list[3],
      index: 2,
    });
    expect(neighboursIn(items, span.offset, 7, 3, 'race', 'e')).toMatchObject({
      previous: list[3],
      next: list[5],
      index: 4,
    });
  });

  it('has no neighbour past the ends', () => {
    const span = windowAround(0);
    expect(span.offset).toBe(0);
    const found = neighboursIn(list.slice(0, span.limit), 0, 7, 0, 'race', 'a');
    expect(found?.previous).toBeUndefined();
    expect(found?.next).toBe(list[1]);
    const last = neighboursIn(list.slice(5), 5, 7, 6, 'race', 'g');
    expect(last?.next).toBeUndefined();
  });

  it('needs the photo near its place and in its album', () => {
    expect(neighboursIn(list, 0, 7, 0, 'race', 'd')).toBeUndefined();
    expect(neighboursIn(list, 0, 7, 3, 'other', 'd')).toBeUndefined();
  });
});
