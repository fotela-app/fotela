// Where files dropped on the page go: what the toolbar above the photos stands for, the library and the album open in it.
import { useEffect, useMemo, useSyncExternalStore } from "react";
import { useLibraries } from "../api/queries";
import { useScope } from "../organise/selection";
import type { Destination } from "./uploads";

let place: Destination | null = null;
const listeners = new Set<() => void>();

function set(next: Destination | null): void {
  place = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Where files go from the page shown, or `null` where nothing can be added. */
export function usePlace(): Destination | null {
  return useSyncExternalStore(subscribe, () => place);
}

/** For the toolbar of the library `slug`: the place it stands for, kept for the whole page while it is shown. */
export function usePlaceHere(slug: string): Destination | null {
  const library = useLibraries({ enabled: slug !== "" }).data?.find((one) => one.slug === slug);
  const scope = useScope();
  const album = scope?.slug === slug ? scope.album : undefined;
  // `uploads` is false for an external library, whose folder is never written to.
  const open = library !== undefined && library.uploads && library.level !== "reader";
  const name = library?.name;
  const albumId = album?.id;
  const title = album?.title;
  const here = useMemo<Destination | null>(
    () =>
      !open || name === undefined
        ? null
        : { slug, library: name, ...(albumId === undefined || title === undefined ? {} : { album: { id: albumId, title } }) },
    [open, slug, name, albumId, title],
  );
  useEffect(() => {
    set(here);
    return () => set(null);
  }, [here]);
  return here;
}

export const nameOf = (to: Destination): string => to.album?.title ?? to.library;
