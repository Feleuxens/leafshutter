// Selecting photos in the admin album view: click toggles, Shift extends a
// range from the last clicked photo, select all, and ranges dragged on phones.
export interface Selection {
  ids: ReadonlySet<string>;
  /** The photo a Shift range starts from. */
  anchor?: string;
}

export const EMPTY: Selection = { ids: new Set() };

export function toggle(selection: Selection, id: string): Selection {
  const ids = new Set(selection.ids);
  if (ids.has(id)) ids.delete(id);
  else ids.add(id);
  return { ids, anchor: id };
}

/** Adds everything between the anchor and `id` (in display order). */
export function extend(selection: Selection, id: string, order: readonly string[]): Selection {
  const from = selection.anchor ? order.indexOf(selection.anchor) : -1;
  const to = order.indexOf(id);
  if (from === -1 || to === -1) return toggle(selection, id);
  const [a, b] = from < to ? [from, to] : [to, from];
  const ids = new Set(selection.ids);
  for (const item of order.slice(a, b + 1)) ids.add(item);
  return { ids, anchor: selection.anchor };
}

/** The range from `start` to `end` added to what was selected before the drag. */
export function dragRange(
  before: Selection,
  start: string,
  end: string,
  order: readonly string[],
): Selection {
  return extend({ ids: before.ids, anchor: start }, end, order);
}

export function all(order: readonly string[]): Selection {
  return { ids: new Set(order), anchor: order[0] };
}

/** `ids` moved in front of `target`, keeping their relative order. */
export function moveBefore(
  order: readonly string[],
  ids: ReadonlySet<string>,
  target: string,
): string[] {
  const moving = order.filter((id) => ids.has(id));
  const rest = order.filter((id) => !ids.has(id));
  const at = rest.indexOf(target);
  if (at === -1) return [...rest, ...moving];
  return [...rest.slice(0, at), ...moving, ...rest.slice(at)];
}
