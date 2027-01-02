// Photos taken out of a person's ("Not Mum"): each of their faces on them is said not to be theirs. The photos leave
// the page at once, the answers go through the outbox, and the last ones taken out can be put back.
import { useQueryClient, type InfiniteData, type QueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { useFaceQueue, usePersons } from "../api/queries";
import type { Asset, AssetFace, NamedPerson, PersonFace, TimelinePage } from "../api/shapes";
import { takeOutRecords, putBackRecords, type Face } from "./answers";
import { useOutbox } from "./outbox";

export type Who = { id: string; name: string };
/** A photo and the faces on it that are the person's. */
export type Theirs = { asset: string; faces: readonly PersonFace[] };
/** `had`: how many photos the person had before, where that was known. */
export type TakenOut = { slug: string; person: Who; photos: readonly Theirs[]; had: number | undefined };

let last: TakenOut | null = null;
/** Something was taken out or put back since the page was opened: what the server makes of it is still to be shown. */
let changed = false;
const listeners = new Set<() => void>();

function set(next: TakenOut | null, nowChanged: boolean): void {
  if (next === last && nowChanged === changed) return;
  last = next;
  changed = nowChanged;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Nothing to put back any more: the page it was done on is left. */
export const forgetTakenOut = (): void => set(null, false);

const facesOf = (photos: readonly Theirs[], which: (face: PersonFace) => boolean = () => true): Face[] =>
  photos.flatMap((photo) => photo.faces.filter(which).map((face) => ({ asset: photo.asset, box: face.box })));

/** The faces as the photo's detail shows them, where it has been read. */
function showOn(client: QueryClient, photos: readonly Theirs[], shown: (face: PersonFace) => AssetFace): void {
  for (const photo of photos) {
    const by = new Map(photo.faces.map((face) => [face.box.join(","), face]));
    client.setQueryData<Asset>(["asset", photo.asset], (now) =>
      now?.faces === undefined
        ? now
        : {
            ...now,
            faces: now.faces.map((one) => {
              const face = by.get(one.box.join(","));
              return face === undefined ? one : shown(face);
            }),
          },
    );
  }
}

export function useTakenOut() {
  const client = useQueryClient();
  const outbox = useOutbox();
  const now = useSyncExternalStore(subscribe, () => last);
  const hasChanged = useSyncExternalStore(subscribe, () => changed);
  return {
    last: now,
    changed: hasChanged,
    /** These photos are not `person`'s. */
    takeOut(slug: string, person: Who, photos: readonly Theirs[]): void {
      const theirs = photos.filter((photo) => photo.faces.length > 0);
      if (theirs.length === 0) return;
      const gone = new Set(theirs.map((photo) => photo.asset));
      client.setQueriesData<InfiniteData<TimelinePage>>(
        { queryKey: ["collection", slug, "person", person.id] },
        (data) => data && { ...data, pages: data.pages.map((page) => ({ ...page, items: page.items.filter((one) => !gone.has(one.id)) })) },
      );
      showOn(client, theirs, (face) => ({ box: face.box, state: "unknown" }));
      outbox.send(slug, takeOutRecords(person.id, facesOf(theirs)));
      const people = client.getQueryData<{ people: NamedPerson[] }>(["faces", slug, "people"])?.people;
      set({ slug, person, photos: theirs, had: people?.find((one) => one.person_id === person.id)?.faces }, true);
    },
    /** The last photos taken out are theirs again, each face as it was: named, or matched. */
    putBack(): void {
      if (last === null) return;
      const { slug, person, photos } = last;
      showOn(client, photos, (face) => ({
        box: face.box,
        person_id: person.id,
        name: person.name,
        ...(face.named ? { state: "assigned" } : { state: "suggested", matched: true }),
      }));
      outbox.send(slug, putBackRecords(person.id, facesOf(photos, (face) => face.named), facesOf(photos, (face) => !face.named)));
      set(null, true);
    },
    /** The line closed; what the server makes of it is still shown. */
    dismiss: () => set(null, changed),
  };
}

/**
 * How many others left the person's photos with those taken out. A matched face takes none with it; one
 * somebody had named may, as others were matched from it. 0 until the server has compared the faces again and the people are read again.
 */
export function useOthersLeft(slug: string): number {
  const now = useSyncExternalStore(subscribe, () => last);
  const people = usePersons(slug, { enabled: now !== null }).data;
  const left = people?.find((one) => one.person_id === now?.person.id)?.faces;
  if (now?.had === undefined || left === undefined) return 0;
  return Math.max(0, now.had - facesOf(now.photos).length - left);
}

/**
 * While `enabled`, a person's photos are read again each time the server has compared the faces again: what
 * was matched from a named face taken out leaves too, and comes back with it.
 */
export function useComparedAgain(slug: string, enabled: boolean): void {
  const client = useQueryClient();
  const current = useFaceQueue(slug, { enabled }).data?.current;
  const was = useRef(current);
  useEffect(() => {
    if (was.current === false && current === true) {
      void client.invalidateQueries({ queryKey: ["collection", slug] });
      void client.invalidateQueries({ queryKey: ["faces", slug, "people"] });
    }
    was.current = current;
  }, [client, slug, current]);
}
