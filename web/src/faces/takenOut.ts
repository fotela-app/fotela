// Photos taken out of a person's ("Not Mum"): each of their faces on them is said not to be theirs. The photos leave
// the page at once, the answers go through the outbox, and the last ones taken out can be put back.
import { useQueryClient, type InfiniteData, type QueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { useFaceQueue } from "../api/queries";
import type { Asset, AssetFace, PersonFace, TimelinePage } from "../api/shapes";
import { takeOutRecords, putBackRecords, type Face } from "./answers";
import { useOutbox } from "./outbox";

export type Who = { id: string; name: string };
/** A photo and the faces on it that are the person's. */
export type Theirs = { asset: string; faces: readonly PersonFace[] };
export type TakenOut = { slug: string; person: Who; photos: readonly Theirs[] };

let last: TakenOut | null = null;
const listeners = new Set<() => void>();

function set(next: TakenOut | null): void {
  if (next === last) return;
  last = next;
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

/** Nothing to put back any more: the page it was done on is left. */
export const forgetTakenOut = (): void => set(null);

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
  return {
    last: now,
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
      set({ slug, person, photos: theirs });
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
      set(null);
    },
    dismiss: forgetTakenOut,
  };
}

/**
 * While `enabled`, a person's photos are read again each time the server has compared the faces again: others like one
 * taken out leave too.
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
