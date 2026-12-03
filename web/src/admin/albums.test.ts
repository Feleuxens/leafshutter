import { describe, expect, it } from 'vitest';

import { buildTree, dateRange, filterTree, type Album } from './albums';

const album = (
  id: string,
  title: string,
  parent: string | null,
  effective: Album['effective'] = 'private',
): Album =>
  ({
    id,
    title,
    parent,
    effective,
    visibility: effective,
    photo_count: 0,
    video_count: 0,
  }) as Album;

const albums = [
  album('a', 'Running events', null, 'public'),
  album('b', 'City Run 2026', 'a', 'public'),
  album('c', 'Relay', 'b', 'unlisted'),
  album('d', 'Old town', null),
  album('e', 'Someone else’s child', 'zzz'),
];

describe('album tree', () => {
  it('nests albums and keeps orphans at the top', () => {
    const tree = buildTree(albums);
    expect(tree.map((n) => n.album.id)).toEqual(['a', 'd', 'e']);
    expect(tree[0].children[0].children[0].album.id).toBe('c');
  });

  it('keeps the ancestors of matches', () => {
    const tree = filterTree(buildTree(albums), { text: 'relay', level: 'all' });
    expect(tree.map((n) => n.album.id)).toEqual(['a']);
    expect(tree[0].children[0].children.map((n) => n.album.id)).toEqual(['c']);
    expect(
      filterTree(buildTree(albums), { text: '', level: 'unlisted' })[0].children[0].children[0]
        .album.id,
    ).toBe('c');
    expect(filterTree(buildTree(albums), { text: 'nothing', level: 'all' })).toEqual([]);
  });

  it('formats date ranges', () => {
    const a = {
      ...album('x', 'X', null),
      first_capture: '2026-10-18T09:00:00Z',
      last_capture: '2026-10-19T10:00:00Z',
    };
    expect(dateRange(a, 'en')).toMatch(/^Oct 18\s–\s19, 2026$/);
    expect(dateRange({ ...album('y', 'Y', null), event_date: '2026-09-21' }, 'de')).toMatch(
      /21\..*Sept.*2026/,
    );
    expect(dateRange(album('z', 'Z', null), 'en')).toBe('');
  });
});
