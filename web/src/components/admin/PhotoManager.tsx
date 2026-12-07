// An album's photos in the admin area, or the photos without an album: select many (click, Shift for a range,
// Ctrl/Cmd+A for all, drag across on phones), then move them, make one the
// cover, trash them, edit title, description and HDR display together, or
// add and remove tags, shift their capture times, or remove metadata from their originals. One photo
// at a time can be replaced with a new file. In manual
// order, selected photos can be dragged to a new place. Escape clears.
import { useCallback, useEffect, useRef, useState, type DragEvent, type TouchEvent } from 'react';

import {
  all,
  dragRange,
  EMPTY,
  extend,
  moveBefore,
  toggle,
  type Selection,
} from '../../admin/selection';
import type { Removal } from '../../admin/metadata';
import { uploadReplacement } from '../../admin/replace';
import { browserApi, csrfHeader } from '../../api/browser';
import type { components } from '../../api/schema';
import { t, type Language, type MessageKey } from '../../i18n';
import { noticeText, type Notice } from '../../lib/notice';
import { VideoBadge } from '../ui/VideoBadge';
import { CaptureShift } from './CaptureShift';
import { RemovalChoices } from './MetadataChoices';
import { PosterMoment } from './PosterMoment';
import { Thumb } from './Thumb';
import { StatusLine, type Status } from './StatusLine';

type Item = components['schemas']['AlbumItem'];

interface Props {
  lang: Language;
  /** The album's short ID; left out for the photos without an album. */
  album?: string;
  items: Item[];
  manual: boolean;
  /** Albums the photos can move to. */
  targets: { id: string; label: string }[];
  /** Categories to choose from: slug and name. */
  categories: { id: string; label: string }[];
  /** The album's default category (slug), which photos inherit. */
  albumCategory: string | null;
  /** Names of the manual tags there are, suggested while typing. */
  tagNames: string[];
  /** The user is an admin, who may regenerate derivatives. */
  admin?: boolean;
  /** Views, downloads and shares of the photos that have any, by short ID. */
  counts?: Record<string, ItemCounts>;
  /** Metadata removed from replacement files, as from new uploads. */
  removeDefault?: Removal[];
  /** The user may change the album: its owner or an admin, who may show
   * hidden photos again. */
  canEdit?: boolean;
}

type ItemCounts = components['schemas']['Window'];
/** The album's order, or most viewed first. */
type PhotoSort = 'default' | 'views_30d' | 'views_all';

/** The category choice that sends photos back to their album's default. */
const INHERIT = '__album';
/** The category choice for no category, whatever the album's default (the
 * API's word for it). */
const NONE = 'none';
/** The move target that takes photos out of their album. */
const UNFILE = '__unfile';

export function PhotoManager({
  lang,
  album,
  items: initial,
  counts = {},
  manual,
  targets,
  categories,
  albumCategory,
  tagNames: initialTagNames,
  admin = false,
  removeDefault = [],
  canEdit = false,
}: Props) {
  const tr = (k: MessageKey, values?: Record<string, string>) => t(lang, k, values);
  const [albumItems, setItems] = useState(initial);
  const [sort, setSort] = useState<PhotoSort>('default');
  const number = new Intl.NumberFormat(lang);
  const viewsOf = (id: string) => {
    const c = counts[id];
    if (!c) return 0;
    return sort === 'views_30d' ? c.last_30_days.views : c.all_time.views;
  };
  // Most viewed first; the album's order among equals. Reordering by drag
  // works only in the album's own order.
  const items =
    sort === 'default'
      ? albumItems
      : albumItems
          .map((item, index) => ({ item, index }))
          .sort((a, b) => viewsOf(b.item.id) - viewsOf(a.item.id) || a.index - b.index)
          .map(({ item }) => item);
  const reorderable = album !== undefined && manual && sort === 'default';
  const [selection, setSelection] = useState<Selection>(EMPTY);
  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [hdr, setHdr] = useState<'' | 'on' | 'off'>('');
  const [category, setCategory] = useState('');
  const [target, setTarget] = useState('');
  const [remove, setRemove] = useState<Removal[]>([]);
  const [newTag, setNewTag] = useState('');
  const [tagNames, setTagNames] = useState(initialTagNames);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState<Status>();
  const [dragged, setDragged] = useState<string>();
  const touchDrag = useRef<{ start: string; before: Selection } | null>(null);
  const replacePicker = useRef<HTMLInputElement>(null);
  const [sheetOpen, setSheetOpen] = useState(false);
  // Reordering by drag is for mice; on touch screens dragging selects.
  const [touch, setTouch] = useState(false);
  useEffect(() => {
    const query = window.matchMedia('(pointer: coarse)');
    const update = () => setTouch(query.matches);
    update();
    query.addEventListener('change', update);
    return () => query.removeEventListener('change', update);
  }, []);
  const order = items.map((i) => i.id);
  const chosen = items.filter((i) => selection.ids.has(i.id));
  const count = chosen.length;
  // HDR delivery is for photos; HDR videos play in SDR until HDR renditions exist.
  // HDR photos and HDR videos: both can be shown in SDR only.
  const hdrCount = chosen.filter((i) => i.hdr).length;
  // The poster moment is chosen for one processed video at a time.
  const video =
    count === 1 && chosen[0].kind === 'video' && chosen[0].duration_ms != null
      ? chosen[0]
      : undefined;

  // Keyboard: Ctrl/Cmd+A selects all, Escape clears.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if ((event.target as HTMLElement | null)?.closest('input, textarea, select')) return;
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'a') {
        event.preventDefault();
        setSelection(all(items.map((i) => i.id)));
      } else if (event.key === 'Escape') {
        setSelection(EMPTY);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [items]);

  // The title field shows the shared title, or a hint that the photos differ.
  const sharedTitle = () => {
    const titles = new Set(chosen.map((i) => i.title));
    return titles.size === 1 ? [...titles][0] : undefined;
  };

  const report = useCallback(
    (result: components['schemas']['TrashBatchResult'] | undefined, done: MessageKey) => {
      if (!result) {
        setStatus({ kind: 'error', text: tr('settings.failed') });
      } else if (result.failed.length > 0) {
        const names = result.failed
          .map((f) => {
            const item = items.find((i) => i.id === f.id);
            return `${item?.title || item?.filename || f.id} (${f.message})`;
          })
          .join(', ');
        setStatus({ kind: 'error', text: tr('photos.failed', { names }) });
      } else {
        setStatus({ kind: 'ok', text: tr(done, { count: String(result.done.length) }) });
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [items, lang],
  );

  async function batch(changes: components['schemas']['MediaChanges'], done: MessageKey) {
    setBusy(true);
    setStatus(undefined);
    const ids = chosen.map((i) => i.id);
    const { data } = await browserApi()
      .POST('/api/v1/media/batch', {
        params: { header: await csrfHeader() },
        body: { items: ids, changes },
      })
      .catch(() => ({ data: undefined }));
    setBusy(false);
    report(data, done);
    if (!data) return;
    const ok = new Set(data.done);
    // Show the changes at once: edited values, moved and trashed photos gone.
    setItems((list) =>
      list
        .filter(
          (i) =>
            !(
              ok.has(i.id) &&
              (changes.trash || changes.unfile || (changes.album && changes.album !== album))
            ),
        )
        .map((i) =>
          ok.has(i.id)
            ? {
                ...i,
                title: changes.title ?? i.title,
                hdr_enabled: changes.hdr ?? i.hdr_enabled,
                hidden: changes.hidden ?? i.hidden,
                ...(changes.category === undefined
                  ? {}
                  : changes.category === ''
                    ? { category: albumCategory, category_set: false }
                    : changes.category === NONE
                      ? { category: null, category_set: true }
                      : { category: changes.category, category_set: true }),
              }
            : i,
        ),
    );
    setSelection({
      ids: new Set(
        [...selection.ids].filter(
          (id) => !ok.has(id) || !(changes.trash || changes.album || changes.unfile),
        ),
      ),
    });
  }

  async function apply() {
    const changes: components['schemas']['MediaChanges'] = {};
    if (title.trim()) changes.title = title.trim();
    if (description.trim()) changes.description = description.trim();
    if (hdr && hdrCount > 0) changes.hdr = hdr === 'on';
    if (category) changes.category = category === INHERIT ? '' : category;
    if (
      !changes.title &&
      !changes.description &&
      changes.hdr === undefined &&
      changes.category === undefined
    ) {
      setStatus({ kind: 'error', text: tr('photos.nothingToApply') });
      return;
    }
    await batch(changes, 'photos.applied');
    setTitle('');
    setDescription('');
    setHdr('');
    setCategory('');
  }

  // Tags of the selection: editors' tags can be taken off; camera and lens
  // tags follow the metadata and are only shown.
  const selectionTags = new Map<string, { name: string; kind: string; count: number }>();
  for (const item of chosen) {
    for (const tag of item.tags ?? []) {
      const known = selectionTags.get(tag.slug);
      selectionTags.set(tag.slug, {
        name: tag.name,
        kind: tag.kind,
        count: (known?.count ?? 0) + 1,
      });
    }
  }

  /** The photos as the server has them now. */
  async function load() {
    const { data } = await (
      album === undefined
        ? browserApi().GET('/api/v1/unfiled-media')
        : browserApi().GET('/api/v1/albums/{id}/media', { params: { path: { id: album } } })
    ).catch(() => ({ data: undefined }));
    return data;
  }

  /** The photos again after a time shift: their times and new order. */
  async function reloadItems() {
    const data = await load();
    if (data) setItems(data);
  }

  /** The tags of every photo, from the server, after tags changed. */
  async function reloadTags() {
    const data = await load();
    if (!data) return;
    const tags = new Map(data.map((i) => [i.id, i.tags]));
    setItems((list) => list.map((i) => ({ ...i, tags: tags.get(i.id) ?? i.tags })));
  }

  async function addTag() {
    const name = newTag.trim();
    if (!name) return;
    await batch({ add_tags: [name] }, 'photos.tagAdded');
    setNewTag('');
    setTagNames((names) =>
      names.some((n) => n.toLowerCase() === name.toLowerCase()) ? names : [...names, name],
    );
    await reloadTags();
  }

  async function removeTag(slug: string) {
    await batch({ remove_tags: [slug] }, 'photos.tagRemoved');
    await reloadTags();
  }

  // For good: the fields are deleted from the originals and the database.
  async function removeMetadata() {
    if (remove.length === 0) return;
    if (!window.confirm(tr('photos.removeConfirm', { count: String(count) }))) return;
    await batch({ remove_metadata: remove }, 'photos.removeQueued');
    setRemove([]);
  }

  // For good, skipping the trash: the originals and every file made from them.
  async function deleteForGood() {
    if (!window.confirm(tr('photos.deleteConfirm', { count: String(count) }))) return;
    setBusy(true);
    setStatus(undefined);
    const { data } = await browserApi()
      .POST('/api/v1/admin/trash/delete', {
        params: { header: await csrfHeader() },
        body: { items: chosen.map((i) => ({ kind: i.kind, id: i.id })) },
      })
      .catch(() => ({ data: undefined }));
    setBusy(false);
    report(data, 'photos.deleted');
    if (!data) return;
    const gone = new Set(data.done);
    setItems((list) => list.filter((i) => !gone.has(i.id)));
    setSelection({ ids: new Set([...selection.ids].filter((id) => !gone.has(id))) });
  }

  async function showAgain() {
    await batch({ hidden: false }, 'photos.shownAgain');
  }

  async function replace(file: File, item: Item) {
    setBusy(true);
    setStatus({ kind: 'ok', text: tr('photos.replacing', { percent: '0' }) });
    try {
      const result = await uploadReplacement(file, item.id, removeDefault, (share) =>
        setStatus({
          kind: 'ok',
          text: tr('photos.replacing', { percent: String(Math.round(share * 100)) }),
        }),
      );
      if (result.status === 'accepted') {
        setItems((list) => list.map((i) => (i.id === item.id ? { ...i, replacing: true } : i)));
        setStatus({ kind: 'ok', text: tr('photos.replaceQueued') });
      } else {
        setStatus({ kind: 'error', text: noticeText(lang, result) });
      }
    } catch (error) {
      const reason = noticeText(lang, error as Notice) || tr('upload.error.network');
      setStatus({ kind: 'error', text: tr('photos.replaceFailed', { reason }) });
    }
    setBusy(false);
  }

  async function setCover() {
    if (album === undefined) return;
    const [photo] = chosen;
    const { response } = await browserApi()
      .PATCH('/api/v1/albums/{id}', {
        params: { path: { id: album }, header: await csrfHeader() },
        body: { cover: photo.id },
      })
      .catch(() => ({ response: undefined }));
    setStatus(
      response?.ok
        ? { kind: 'ok', text: tr('photos.coverSet') }
        : { kind: 'error', text: tr('settings.failed') },
    );
  }

  async function regenerate() {
    setBusy(true);
    setStatus(undefined);
    let failed = false;
    for (const photo of chosen) {
      const { response } = await browserApi()
        .POST('/api/v1/admin/regenerations', {
          params: { header: await csrfHeader() },
          body: { scope: 'photo', id: photo.id },
        })
        .catch(() => ({ response: undefined }));
      failed ||= !response?.ok;
    }
    setBusy(false);
    setStatus(
      failed
        ? { kind: 'error', text: tr('settings.failed') }
        : { kind: 'ok', text: tr('regenerate.queuedPhotos', { count: String(chosen.length) }) },
    );
  }

  async function reorder(targetId: string) {
    if (album === undefined) return;
    const moving = selection.ids.has(dragged ?? '') ? selection.ids : new Set([dragged!]);
    if (moving.has(targetId)) return;
    const next = moveBefore(order, moving, targetId);
    const previous = items;
    setItems(next.map((id) => items.find((i) => i.id === id)!));
    const { response } = await browserApi()
      .POST('/api/v1/albums/{id}/media/order', {
        params: { path: { id: album }, header: await csrfHeader() },
        body: { items: order.filter((id) => moving.has(id)), before: targetId },
      })
      .catch(() => ({ response: undefined }));
    if (!response?.ok) {
      setItems(previous);
      setStatus({ kind: 'error', text: tr('settings.failed') });
    }
  }

  function click(id: string, shift: boolean) {
    setSelection((s) => (shift ? extend(s, id, order) : toggle(s, id)));
  }

  // Phones: tap selects; dragging across photos selects the range. Touch
  // events, because the browser may cancel the pointer to scroll.
  function onTouchStart(event: TouchEvent, id: string) {
    if (selection.ids.size === 0 || event.touches.length !== 1) return;
    touchDrag.current = { start: id, before: selection };
  }
  function onTouchMove(event: TouchEvent) {
    const drag = touchDrag.current;
    const point = event.touches[0];
    if (!drag || !point) return;
    const under = document
      .elementFromPoint(point.clientX, point.clientY)
      ?.closest<HTMLElement>('[data-photo]');
    const id = under?.dataset.photo;
    if (id && id !== drag.start) setSelection(dragRange(drag.before, drag.start, id, order));
  }

  return (
    <div className="ls-photo-manager" data-selecting={count > 0 || undefined}>
      {count > 0 && (
        <div className="ls-select-bar" role="toolbar" aria-label={tr('photos.actions')}>
          <strong>{tr('photos.selected', { count: String(count) })}</strong>
          <button type="button" className="ls-link-button" onClick={() => setSelection(all(order))}>
            {tr('photos.selectAll', { count: String(items.length) })}
          </button>
          <span className="ls-select-actions">
            <select
              aria-label={tr('photos.moveTo')}
              value={target}
              onChange={(e) => setTarget(e.target.value)}
            >
              <option value="">{tr('photos.moveTo')}</option>
              {targets
                .filter((a) => a.id !== album)
                .map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.label}
                  </option>
                ))}
              {album !== undefined && canEdit && (
                <option value={UNFILE}>{tr('photos.unfile')}</option>
              )}
            </select>
            <button
              type="button"
              className="ls-button ls-button--secondary"
              disabled={busy || !target}
              onClick={() =>
                void (target === UNFILE
                  ? batch({ unfile: true }, 'photos.unfiled')
                  : batch({ album: target }, 'photos.moved'))
              }
            >
              {tr('photos.move')}
            </button>
            {album !== undefined && (
              <button
                type="button"
                className="ls-button ls-button--secondary"
                disabled={busy || count !== 1}
                onClick={() => void setCover()}
              >
                {tr('photos.cover')}
              </button>
            )}
            {admin && (
              <button
                type="button"
                className="ls-button ls-button--secondary"
                disabled={busy}
                onClick={() => void regenerate()}
              >
                {tr('regenerate.photos')}
              </button>
            )}
            <button
              type="button"
              className="ls-button ls-button--danger"
              disabled={busy}
              onClick={() => void batch({ trash: true }, 'photos.trashed')}
            >
              {tr('photos.trash')}
            </button>
            <button
              type="button"
              className="ls-link-button ls-link-button--danger"
              disabled={busy}
              onClick={() => void deleteForGood()}
            >
              {tr('photos.delete')}
            </button>
          </span>
        </div>
      )}
      <StatusLine status={status} />
      <div className="ls-manager-body">
        <div className="ls-manager-photos">
          <p className="ls-field-hint">
            {tr(touch ? 'photos.hintTouch' : reorderable ? 'photos.hintManual' : 'photos.hint')}
          </p>
          {Object.keys(counts).length > 0 && (
            <label className="ls-field ls-photo-sort">
              <span className="ls-field-label">{tr('photos.sort')}</span>
              <select value={sort} onChange={(e) => setSort(e.target.value as PhotoSort)}>
                <option value="default">{tr('photos.sort.default')}</option>
                <option value="views_30d">{tr('photos.sort.views_30d')}</option>
                <option value="views_all">{tr('photos.sort.views_all')}</option>
              </select>
            </label>
          )}
          <ul
            className="ls-admin-grid"
            role="list"
            onTouchMove={onTouchMove}
            onTouchEnd={() => (touchDrag.current = null)}
            onTouchCancel={() => (touchDrag.current = null)}
          >
            {items.map((item) => {
              const isSelected = selection.ids.has(item.id);
              return (
                <li
                  key={item.id}
                  className="ls-admin-tile"
                  data-photo={item.id}
                  data-selected={isSelected || undefined}
                  draggable={reorderable && !touch}
                  onDragStart={(e: DragEvent) => {
                    setDragged(item.id);
                    e.dataTransfer.effectAllowed = 'move';
                  }}
                  onDragOver={(e: DragEvent) => {
                    if (dragged) e.preventDefault();
                  }}
                  onDrop={(e: DragEvent) => {
                    e.preventDefault();
                    void reorder(item.id);
                    setDragged(undefined);
                  }}
                  onDragEnd={() => setDragged(undefined)}
                  onTouchStart={(e) => onTouchStart(e, item.id)}
                  onClick={(e) => click(item.id, e.shiftKey)}
                >
                  <Thumb
                    image={item.image}
                    sizes="(max-width: 48rem) 33vw, 180px"
                    className="ls-thumb ls-thumb--tile"
                    alt={item.title || item.filename || ''}
                  />
                  <input
                    type="checkbox"
                    className="ls-tile-check"
                    aria-label={item.title || item.filename || item.id}
                    checked={isSelected}
                    onClick={(e) => e.stopPropagation()}
                    onChange={(e) => click(item.id, (e.nativeEvent as MouseEvent).shiftKey)}
                  />
                  {item.owner && (
                    <span className="ls-badge ls-badge--on-photo ls-admin-tile-owner">
                      {item.owner}
                    </span>
                  )}
                  {item.hidden && (
                    <span className="ls-badge ls-badge--on-photo ls-admin-tile-hidden">
                      {tr('photos.hiddenBadge')}
                    </span>
                  )}
                  {viewsOf(item.id) > 0 && (
                    <span className="ls-badge ls-badge--on-photo ls-admin-tile-views">
                      {tr('counts.viewsShort', { count: number.format(viewsOf(item.id)) })}
                    </span>
                  )}
                  {item.kind === 'video' && (
                    <VideoBadge
                      lang={lang}
                      durationMs={item.duration_ms}
                      onPhoto
                      className="ls-admin-tile-kind"
                    />
                  )}
                  {item.replacing ? (
                    <span className="ls-badge ls-badge--on-photo ls-admin-tile-state">
                      {tr('admin.album.replacing')}
                    </span>
                  ) : !item.processed ? (
                    <span className="ls-badge ls-badge--on-photo ls-admin-tile-state">
                      {tr('admin.album.processing')}
                    </span>
                  ) : (
                    item.hdr && (
                      <span
                        className={
                          item.hdr_enabled === false
                            ? 'ls-badge ls-badge--on-photo ls-admin-tile-state'
                            : 'ls-badge ls-badge--hdr ls-badge--on-photo ls-admin-tile-state'
                        }
                      >
                        {item.hdr_enabled === false ? tr('photos.hdrOffBadge') : 'HDR'}
                      </span>
                    )
                  )}
                </li>
              );
            })}
          </ul>
        </div>
        {count > 0 && (
          <aside
            className="ls-edit-panel"
            data-open={sheetOpen || undefined}
            aria-label={tr('photos.edit', { count: String(count) })}
          >
            {/* On phones a bottom sheet: collapsed to this bar until opened,
                so the photos stay visible while selecting. */}
            <button
              type="button"
              className="ls-edit-panel-toggle"
              aria-expanded={sheetOpen}
              onClick={() => setSheetOpen((o) => !o)}
            >
              <h2>{tr('photos.edit', { count: String(count) })}</h2>
            </button>
            <label className="ls-field">
              <span className="ls-field-label">{tr('photos.title')}</span>
              <input
                value={title}
                maxLength={200}
                placeholder={sharedTitle() || tr('photos.differ')}
                onChange={(e) => setTitle(e.target.value)}
              />
            </label>
            <label className="ls-field">
              <span className="ls-field-label">{tr('photos.description')}</span>
              <textarea
                value={description}
                maxLength={5000}
                rows={4}
                placeholder={tr('photos.keep')}
                onChange={(e) => setDescription(e.target.value)}
              />
            </label>
            {hdrCount > 0 && (
              <label className="ls-field">
                <span className="ls-field-label">{tr('photos.hdr')}</span>
                <select value={hdr} onChange={(e) => setHdr(e.target.value as '' | 'on' | 'off')}>
                  <option value="">{tr('photos.hdrKeep')}</option>
                  <option value="on">{tr('photos.hdrOn')}</option>
                  <option value="off">{tr('photos.hdrOff')}</option>
                </select>
                <span className="ls-field-hint">
                  {tr('photos.hdrHint', { count: String(hdrCount) })}
                </span>
              </label>
            )}
            {categories.length > 0 && (
              <label className="ls-field">
                <span className="ls-field-label">{tr('photos.category')}</span>
                <select value={category} onChange={(e) => setCategory(e.target.value)}>
                  <option value="">{tr('photos.categoryKeep')}</option>
                  {album !== undefined && (
                    <option value={INHERIT}>
                      {tr('photos.categoryAlbum', {
                        name:
                          categories.find((c) => c.id === albumCategory)?.label ??
                          tr('photos.categoryNone'),
                      })}
                    </option>
                  )}
                  <option value={NONE}>{tr('photos.categoryNoneOwn')}</option>
                  {categories.map((c) => (
                    <option key={c.id} value={c.id}>
                      {c.label}
                    </option>
                  ))}
                </select>
                <span className="ls-field-hint">{tr('photos.categoryHint')}</span>
              </label>
            )}
            <p className="ls-field-hint">{tr('photos.emptyKeeps')}</p>
            <div className="ls-edit-tags">
              <span className="ls-field-label" id="tags-label">
                {tr('photos.tags')}
              </span>
              {selectionTags.size > 0 && (
                <ul className="ls-chips ls-tag-list" aria-labelledby="tags-label">
                  {[...selectionTags].map(([slug, tag]) => (
                    <li key={slug} className="ls-chip ls-tag-chip">
                      <span>
                        {tag.name}
                        {tag.kind !== 'manual' && (
                          <small className="ls-field-hint">
                            {' '}
                            · {tr(`tags.kind.${tag.kind}` as MessageKey)}
                          </small>
                        )}
                        {count > 1 && tag.count < count && (
                          <small className="ls-field-hint">
                            {' '}
                            · {tr('photos.tagOnSome', { count: String(tag.count) })}
                          </small>
                        )}
                      </span>
                      {tag.kind === 'manual' && (
                        <button
                          type="button"
                          className="ls-tag-remove"
                          disabled={busy}
                          aria-label={tr('photos.tagRemove', { name: tag.name })}
                          onClick={() => void removeTag(slug)}
                        >
                          ×
                        </button>
                      )}
                    </li>
                  ))}
                </ul>
              )}
              <form
                className="ls-tag-add"
                onSubmit={(e) => {
                  e.preventDefault();
                  void addTag();
                }}
              >
                <input
                  value={newTag}
                  maxLength={100}
                  list="tag-suggestions"
                  aria-label={tr('photos.tagNew')}
                  placeholder={tr('photos.tagNew')}
                  onChange={(e) => setNewTag(e.target.value)}
                />
                <datalist id="tag-suggestions">
                  {tagNames.map((name) => (
                    <option key={name} value={name} />
                  ))}
                </datalist>
                <button
                  type="submit"
                  className="ls-button ls-button--secondary"
                  disabled={busy || !newTag.trim()}
                >
                  {tr('photos.tagAdd')}
                </button>
              </form>
            </div>
            <CaptureShift
              lang={lang}
              album={album}
              selected={chosen.map((i) => ({ id: i.id, shift: i.capture_shift_seconds ?? 0 }))}
              disabled={busy}
              onStart={() => {
                setBusy(true);
                setStatus(undefined);
              }}
              onDone={(result, done) => {
                setBusy(false);
                report(result, done);
                if (result) void reloadItems();
              }}
            />
            {video && (
              <PosterMoment
                key={video.id}
                lang={lang}
                video={video}
                onChosen={(posterTimeMs) => {
                  setItems((list) =>
                    list.map((i) =>
                      i.id === video.id ? { ...i, poster_time_ms: posterTimeMs } : i,
                    ),
                  );
                  setStatus({ kind: 'ok', text: tr('photos.posterQueued') });
                }}
                onFailed={(text) => setStatus({ kind: 'error', text })}
              />
            )}
            <button
              type="button"
              className="ls-button ls-button--primary"
              disabled={busy}
              onClick={() => void apply()}
            >
              {tr('photos.apply', { count: String(count) })}
            </button>
            {canEdit && chosen.some((i) => i.hidden) && (
              <div className="ls-edit-replace">
                <span className="ls-field-label">{tr('photos.hidden')}</span>
                <p className="ls-field-hint">{tr('photos.hiddenHint')}</p>
                <button
                  type="button"
                  className="ls-button ls-button--secondary"
                  disabled={busy}
                  onClick={() => void showAgain()}
                >
                  {tr('photos.showAgain')}
                </button>
              </div>
            )}
            {count === 1 && (
              <div className="ls-edit-replace">
                <span className="ls-field-label">{tr('photos.replace')}</span>
                <p className="ls-field-hint">{tr('photos.replaceHint')}</p>
                <input
                  ref={replacePicker}
                  type="file"
                  hidden
                  accept={chosen[0].kind === 'video' ? 'video/*' : 'image/*,.heic,.heif'}
                  onChange={(e) => {
                    const file = e.target.files?.[0];
                    e.target.value = '';
                    if (file) void replace(file, chosen[0]);
                  }}
                />
                <button
                  type="button"
                  className="ls-button ls-button--secondary"
                  disabled={busy}
                  onClick={() => replacePicker.current?.click()}
                >
                  {tr('photos.replaceChoose')}
                </button>
              </div>
            )}
            <div className="ls-edit-removal">
              <RemovalChoices
                lang={lang}
                label={tr('photos.remove')}
                value={remove}
                disabled={busy}
                onChange={setRemove}
              />
              <p className="ls-field-hint">{tr('photos.removeHint')}</p>
              <button
                type="button"
                className="ls-button ls-button--danger"
                disabled={busy || remove.length === 0}
                onClick={() => void removeMetadata()}
              >
                {tr('photos.removeApply', { count: String(count) })}
              </button>
            </div>
          </aside>
        )}
      </div>
    </div>
  );
}
