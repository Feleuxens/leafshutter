// The admin album list: filters by title and visibility, nested albums as an
// expandable tree. Data comes from the page; filtering happens here.
import { useMemo, useState } from 'react';

import {
  buildTree,
  filterTree,
  type Album,
  type AlbumNode,
  type Filter,
  type Level,
} from '../../admin/albums';
import { LevelBadge } from './LevelBadge';
import { Thumb } from './Thumb';

export interface AlbumListLabels {
  filter: string;
  level: string;
  all: string;
  levels: Record<Level, string>;
  inherited: string;
  expand: string;
  collapse: string;
  noMatch: string;
}

interface Row {
  id: string;
  meta: string;
  owner?: string;
}

interface Props {
  albums: Album[];
  /** Date range, counts and owner, formatted by the page in the user's language. */
  rows: Record<string, Row>;
  labels: AlbumListLabels;
}

export function AlbumList({ albums, rows, labels }: Props) {
  const [filter, setFilter] = useState<Filter>({ text: '', level: 'all' });
  const [open, setOpen] = useState<Set<string>>(new Set());
  const tree = useMemo(() => buildTree(albums), [albums]);
  const shown = useMemo(() => filterTree(tree, filter), [tree, filter]);
  const filtering = filter.text.trim() !== '' || filter.level !== 'all';
  // Without sub-albums there is nothing to expand, and no column for it.
  const nested = tree.some((node) => node.children.length > 0);

  const toggle = (id: string) =>
    setOpen((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });

  const render = (nodes: AlbumNode[], depth: number) => (
    <ul className="ls-album-tree" role={depth === 0 ? 'list' : 'group'}>
      {nodes.map(({ album, children }) => {
        const expanded = filtering || open.has(album.id);
        const row = rows[album.id];
        return (
          <li key={album.id}>
            <div className="ls-album-row" style={{ '--depth': depth } as React.CSSProperties}>
              {children.length > 0 ? (
                <button
                  type="button"
                  className="ls-album-toggle"
                  aria-expanded={expanded}
                  aria-label={(expanded ? labels.collapse : labels.expand).replace(
                    '{title}',
                    album.title,
                  )}
                  onClick={() => toggle(album.id)}
                  disabled={filtering}
                >
                  <svg viewBox="0 0 24 24" aria-hidden="true">
                    <path d="m9 6 6 6-6 6" />
                  </svg>
                </button>
              ) : (
                nested && <span className="ls-album-toggle" aria-hidden="true" />
              )}
              <Thumb image={album.cover_image} sizes="64px" />
              <a className="ls-album-link" href={`/settings/albums/${album.id}`}>
                <span className="ls-album-title">{album.title}</span>
                <span className="ls-album-meta">
                  {row?.meta}
                  {row?.owner && <span> · {row.owner}</span>}
                </span>
              </a>
              <LevelBadge
                effective={album.effective ?? album.visibility ?? 'private'}
                own={album.visibility}
                labels={labels.levels}
                inherited={labels.inherited}
              />
            </div>
            {children.length > 0 && expanded && render(children, depth + 1)}
          </li>
        );
      })}
    </ul>
  );

  return (
    <div className="ls-album-list" data-flat={!nested || undefined}>
      <div className="ls-album-filters" role="search">
        <label className="ls-field">
          <span className="ls-field-label">{labels.filter}</span>
          <input
            type="search"
            value={filter.text}
            onChange={(e) => setFilter({ ...filter, text: e.target.value })}
          />
        </label>
        <label className="ls-field">
          <span className="ls-field-label">{labels.level}</span>
          <select
            value={filter.level}
            onChange={(e) => setFilter({ ...filter, level: e.target.value as Filter['level'] })}
          >
            <option value="all">{labels.all}</option>
            {(['public', 'unlisted', 'private'] as const).map((level) => (
              <option key={level} value={level}>
                {labels.levels[level]}
              </option>
            ))}
          </select>
        </label>
      </div>
      {shown.length > 0 ? render(shown, 0) : <p className="ls-admin-lead">{labels.noMatch}</p>}
    </div>
  );
}
