// The page-wide selection: any grid fills it, the bar acts on it. One store, read through hooks that
// re-render only what changed (a tile when its own id toggles, the bar when the count does).
import { useEffect, useSyncExternalStore } from "react";
import { collectionIds, type CollectionFilter } from "../api/queries";
import type { Item } from "../api/shapes";

/** The view a selection belongs to. `key` changes when the view does (another library, album, tag, or screen). */
export type Scope = {
  key: string;
  slug: string;
  /** May this person change the library? A reader gets no selection at all. */
  writer: boolean;
  /** What Ctrl/Cmd+A selects, through collectionIds; absent on the dated timeline (no select all there). */
  all?: CollectionFilter;
  /** In an album view: the bar offers "Remove from album". */
  album?: { id: string; title: string };
  /** On a person's page: the bar offers "Not {name}". */
  person?: { id: string; name: string };
  /** In a tag view: the bar offers "Remove tag". */
  tag?: string;
  /** The favourites view: the bar always offers Unfavourite. */
  favorites?: boolean;
};

export type Selection = {
  /** A screen says which view it is (null when it shows none); a different key empties the selection. */
  setScope(scope: Scope | null): void;
  scope(): Scope | null;
  has(id: string): boolean;
  count(): number;
  ids(): string[];
  /** What is known of selected items (for flags and names): items given when selecting. */
  item(id: string): Item | undefined;
  toggle(id: string, item?: Item): void;
  select(ids: readonly string[], items?: readonly Item[]): void;
  unselect(ids: readonly string[]): void;
  clear(): void;
  anchor(): string | null;
  setAnchor(id: string | null): void;
  subscribe(listener: () => void): () => void;
};

export function createSelection(): Selection {
  // A Map keeps the order the ids were selected in.
  const chosen = new Map<string, Item | undefined>();
  let scope: Scope | null = null;
  let anchor: string | null = null;
  const listeners = new Set<() => void>();
  const changed = () => {
    for (const listener of listeners) listener();
  };
  const drop = () => {
    chosen.clear();
    anchor = null;
  };
  return {
    setScope(next) {
      const effective = next !== null && next.writer ? next : null;
      if (effective === scope) return;
      if (effective?.key !== scope?.key) drop();
      scope = effective;
      changed();
    },
    scope: () => scope,
    has: (id) => chosen.has(id),
    count: () => chosen.size,
    ids: () => [...chosen.keys()],
    item: (id) => chosen.get(id),
    toggle(id, item) {
      if (scope === null) return;
      if (chosen.has(id)) chosen.delete(id);
      else chosen.set(id, item);
      anchor = id;
      changed();
    },
    select(ids, items = []) {
      if (scope === null) return;
      const known = new Map(items.map((item) => [item.id, item]));
      let more = false;
      for (const id of ids) {
        const item = known.get(id);
        if (!chosen.has(id)) {
          chosen.set(id, item);
          more = true;
        } else if (item !== undefined) chosen.set(id, item);
      }
      if (more || items.length > 0) changed();
    },
    unselect(ids) {
      let less = false;
      for (const id of ids) less = chosen.delete(id) || less;
      if (less) changed();
    },
    clear() {
      if (chosen.size === 0 && anchor === null) return;
      drop();
      changed();
    },
    anchor: () => anchor,
    setAnchor(id) {
      anchor = id;
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
}

export const selection: Selection = createSelection();

export function useIsSelected(id: string): boolean {
  return useSyncExternalStore(selection.subscribe, () => selection.has(id));
}

export function useSelectionCount(): number {
  return useSyncExternalStore(selection.subscribe, () => selection.count());
}

export function useScope(): Scope | null {
  return useSyncExternalStore(selection.subscribe, () => selection.scope());
}

/** For a screen: declare the view while mounted; on unmount set null. Does nothing for a reader. */
export function useSelectionScope(scope: Scope | null): void {
  const signature = JSON.stringify(scope);
  useEffect(() => {
    selection.setScope(scope);
    // The scope is made again every render; its content is what matters.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [signature]);
  useEffect(() => () => selection.setScope(null), []);
}

/** Ctrl/Cmd+A: every id of `scope.all` (fetched), selected. Does nothing without `scope.all`. */
export async function selectAll(store: Selection = selection): Promise<void> {
  const scope = store.scope();
  if (scope === null || scope.all === undefined) return;
  const ids = await collectionIds(scope.slug, scope.all);
  if (store.scope()?.key !== scope.key) return;
  store.select(ids);
}
