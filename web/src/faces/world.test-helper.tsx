// A made-up server for the faces' tests: the contract's answers (api.md, 2026-12-05), held in `world`, changed by the
// operations the page sends, and the page opened at an address.
import { QueryClientProvider } from "@tanstack/react-query";
import { render } from "@testing-library/react";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { vi } from "vitest";
import { createQueryClient } from "../api/queries";
import type { AssetFace, FaceQueue, FacesState, Item, NamedPerson } from "../api/shapes";
import { createAppRouter } from "../router";
import { resetOutbox } from "./outbox";

export const box = (n: number) => [n * 100, 800, 900, 1100];
export const face = (n: number) => ({ asset: `A${n}`, box: box(n) });

export const mum: NamedPerson = { person_id: "P1", name: "Mum", faces: 412, cover: face(90) };
export const dad: NamedPerson = { person_id: "P2", name: "Dad", faces: 37, cover: face(91) };

export const facesOn = (more: Partial<FacesState> = {}): FacesState => ({
  enabled: true,
  model: "sface",
  models: [
    { name: "sface", available: true },
    { name: "edgeface", available: false, personal_use_only: true },
  ],
  progress: { done: 5300, total: 5300, running: false },
  counts: { people: 2, suggestions: 0, groups: 1, few: 0, skipped: 3, unmatched: 0 },
  ...more,
});

/** The counts of a queue whose lists are whole: as many as it lists. */
export const countsOf = (queue: Omit<FaceQueue, "counts">, people = 2): FaceQueue["counts"] => ({
  people,
  suggestions: queue.suggestions.reduce((sum, person) => sum + person.faces.length, 0),
  groups: queue.groups.length,
  few: queue.few.length,
  skipped: queue.skipped.suggestions.reduce((sum, person) => sum + person.faces.length, 0) + queue.skipped.groups.length,
  unmatched: queue.unmatched.length,
});

/** Mum's faces `faces`, skipped. */
export const skippedMum = (faces: FaceQueue["suggestions"][number]["faces"]): FaceQueue["suggestions"] => [{ person_id: "P1", name: "Mum", faces }];

/** A queue with `more` (three skipped faces that match Mum, and a group, unless given); its counts are as many as it lists unless given. */
export const queueOf = (more: Partial<FaceQueue> = {}): FaceQueue => {
  const lists = {
    suggestions: [],
    groups: [{ group_id: "A10:1000,800,900,1100", faces: [10, 11, 12].map(face), size: 3 }],
    few: [],
    skipped: { suggestions: skippedMum([1, 2, 3].map((n) => ({ ...face(n), similarity: 0.8 - n / 100, alike: [] }))), groups: [] },
    unmatched: [],
    more: false,
    current: true,
    ...more,
  };
  return { ...lists, counts: more.counts ?? countsOf(lists) };
};

/** The queue `now` after a change to `was`, counted as the server counts: what is left of the whole lists, here those listed and those beyond them. */
function recount(was: FaceQueue, now: Omit<FaceQueue, "counts">): FaceQueue {
  const [listed, left] = [countsOf(was, was.counts.people), countsOf(now, was.counts.people)];
  const counts = Object.fromEntries(Object.entries(left).map(([key, count]) => [key, count + was.counts[key as keyof FaceQueue["counts"]] - listed[key as keyof FaceQueue["counts"]]]));
  return { ...now, counts: counts as FaceQueue["counts"] };
}

type Listed = { asset: string; box: number[] };
const keyOf = (one: Listed) => `${one.asset}:${one.box.join(",")}`;

/**
 * The queue with `faces` skipped (as the server lists them: a suggestion whose face is skipped, its faces alike with
 * it; a group's skipped faces as a group of their own), or their skip taken back.
 */
function skippedIn(queue: FaceQueue, faces: readonly Listed[], value: boolean): FaceQueue {
  const these = new Set(faces.map(keyOf));
  const marked = (one: Listed) => these.has(keyOf(one));
  type People = FaceQueue["suggestions"];
  type Groups = FaceQueue["groups"];
  // Each person's faces (each group's) that are, or are not, among these.
  const pick = (people: People, take: boolean): People =>
    people.map((person) => ({ ...person, faces: person.faces.filter((one) => marked(one) === take) })).filter((person) => person.faces.length > 0);
  const pickGroups = (groups: Groups, take: boolean): Groups =>
    groups.map((group) => ({ ...group, faces: group.faces.filter((one) => marked(one) === take) })).filter((group) => group.faces.length > 0);
  const join = (into: People, more: People): People => [
    ...into.map((person) => ({ ...person, faces: [...person.faces, ...(more.find((one) => one.person_id === person.person_id)?.faces ?? [])] })),
    ...more.filter((one) => !into.some((person) => person.person_id === one.person_id)),
  ];
  const joinGroups = (into: Groups, more: Groups): Groups => [
    ...into.map((group) => ({ ...group, faces: [...group.faces, ...(more.find((one) => one.group_id === group.group_id)?.faces ?? [])] })),
    ...more.filter((one) => !into.some((group) => group.group_id === one.group_id)),
  ];
  if (value) {
    const skipped = {
      suggestions: join(queue.skipped.suggestions, pick(queue.suggestions, true)),
      groups: joinGroups(queue.skipped.groups, [...pickGroups(queue.groups, true), ...pickGroups(queue.few, true)]),
    };
    return { ...queue, suggestions: pick(queue.suggestions, false), groups: pickGroups(queue.groups, false), few: pickGroups(queue.few, false), skipped };
  }
  return {
    ...queue,
    suggestions: join(queue.suggestions, pick(queue.skipped.suggestions, true)),
    groups: joinGroups(queue.groups, pickGroups(queue.skipped.groups, true)),
    skipped: { suggestions: pick(queue.skipped.suggestions, false), groups: pickGroups(queue.skipped.groups, false) },
  };
}

export const item = (id: string, captured = "2024-05-02T10:00:00"): Item => ({ id, mime: "image/jpeg", version: "v1", thumb: true, captured });
/** A photo of a person, whose face on it somebody `named` or fotela matched. */
const itemOf = (n: number, named: boolean, captured?: string): Item => ({ ...item(`A${n}`, captured), person_faces: [{ box: box(n), named }] });

export type Op = { op_id: string; op: string; args: Record<string, unknown> };

export function makeWorld() {
  return {
    level: "owner",
    account: { account_id: "U1", login: "anna", name: "Anna", role: "member" },
    /** What `GET …/faces` answers: a state, or a status with no state (404: faces are not for this account). */
    faces: facesOn() as FacesState | number,
    people: [mum, dad] as NamedPerson[],
    /** What `GET /api/v1/family` answers. */
    family: { members: [], relations: [] } as { me?: string; members: unknown[]; relations: unknown[] },
    queue: queueOf(),
    /** The faces of each asset's detail; an asset not here has no `faces`. */
    assetFaces: {} as Record<string, AssetFace[]>,
    /** The photos of each person. */
    photos: { P1: [itemOf(1, true), itemOf(2, false, "2024-05-01T10:00:00")] } as Record<string, Item[]>,
    /** The photos `face.reject` took out of a person's, by person: an assign or a clear puts them back. */
    takenOut: {} as Record<string, Item[]>,
    /** Every operation the server recorded, in order, and every POST to /ops as it came (a resend too). */
    ops: [] as Op[],
    posts: [] as Op[],
    /** How the next POSTs to /ops are answered, in order: a status, a status with the server's sentence, "network" (no answer), or a promise to wait for. */
    answers: [] as (number | { status: number; error: string } | "network" | Promise<void>)[],
    /** What the administrator's route was sent. */
    admin: [] as Record<string, unknown>[],
    reads: [] as string[],
  };
}

export type World = ReturnType<typeof makeWorld>;

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, statusText: "Text" });

function served(world: World) {
  return vi.fn(async (path: string, init?: RequestInit) => {
    const url = new URL(path, "http://x");
    const method = init?.method ?? "GET";
    if (method === "POST" && url.pathname.endsWith("/ops")) {
      const body = JSON.parse(String(init?.body)) as Op;
      world.posts.push(body);
      const next = world.answers.shift();
      if (next === "network") throw new TypeError("Failed to fetch");
      if (typeof next === "number") return json({ error: `refused with ${next}`, code: "x" }, next);
      if (typeof next === "object" && "status" in next) return json({ error: next.error, code: "x" }, next.status);
      if (next !== undefined) await next;
      const duplicate = world.ops.some((one) => one.op_id === body.op_id);
      if (!duplicate) {
        world.ops.push(body);
        const args = body.args as { person_id: string; name: string; into: string; faces: { asset: string; box: number[] }[]; value: boolean };
        // What the asset's faces say after a decision.
        for (const one of body.op.startsWith("face.") ? args.faces : []) {
          const named = world.people.find((person) => person.person_id === args.person_id)?.name ?? "";
          world.assetFaces[one.asset] = (world.assetFaces[one.asset] ?? []).flatMap((was) => {
            if (was.box.join(",") !== one.box.join(",")) return [was];
            if (body.op === "face.assign") return [{ box: was.box, state: "assigned", person_id: args.person_id, name: named }];
            if (body.op === "face.reject" || body.op === "face.clear") return [{ box: was.box, state: "unknown" }];
            return body.op === "face.ignore" && args.value ? [] : [was];
          });
        }
        // A person's photos, by the decisions about their faces.
        if (["face.assign", "face.reject", "face.clear"].includes(body.op)) {
          const these = (one: Item) => args.faces.some((given) => given.asset === one.id);
          const [from, to] = body.op === "face.reject" ? [world.photos, world.takenOut] : [world.takenOut, world.photos];
          const moved = (from[args.person_id] ?? []).filter(these);
          from[args.person_id] = (from[args.person_id] ?? []).filter((one) => !these(one));
          to[args.person_id] = [...(to[args.person_id] ?? []), ...moved].sort((a, b) => a.id.localeCompare(b.id));
        }
        // A decided face is no longer asked about, and the open faces alike a decided one are asked about one by one; a
        // cleared one is not asked again until the next proposal.
        if (body.op === "face.skip") {
          world.queue = recount(world.queue, skippedIn(world.queue, args.faces, args.value));
        }
        if (body.op === "face.assign" || body.op === "face.reject" || (body.op === "face.ignore" && args.value)) {
          const decided = new Set(args.faces.map((one) => `${one.asset}:${one.box.join(",")}`));
          const open = (one: { asset: string; box: number[] }) => !decided.has(`${one.asset}:${one.box.join(",")}`);
          const asked = (faces: FaceQueue["suggestions"][number]["faces"]) =>
            faces.flatMap((one) => {
              const alike = one.alike.filter(open);
              return open(one) ? [{ ...one, alike }] : alike.map((other) => ({ ...other, similarity: one.similarity, alike: [] }));
            });
          const people = (list: FaceQueue["suggestions"]) => list.map((person) => ({ ...person, faces: asked(person.faces) })).filter((person) => person.faces.length > 0);
          const groups = (list: FaceQueue["groups"]) => list.map((group) => ({ ...group, faces: group.faces.filter(open) })).filter((group) => group.faces.length > 0);
          const lists = {
            ...world.queue,
            suggestions: people(world.queue.suggestions),
            groups: groups(world.queue.groups),
            few: groups(world.queue.few),
            skipped: { suggestions: people(world.queue.skipped.suggestions), groups: groups(world.queue.skipped.groups) },
          };
          world.queue = recount(world.queue, lists);
        }
        if (body.op === "person.create") world.people.push({ person_id: args.person_id, name: args.name, faces: 0 });
        if (body.op === "person.rename") world.people = world.people.map((one) => (one.person_id === args.person_id ? { ...one, name: args.name } : one));
        if (body.op === "person.merge" || body.op === "person.delete") world.people = world.people.filter((one) => one.person_id !== args.person_id);
      }
      return json({ seq: world.ops.length, op_id: body.op_id, duplicate });
    }
    if (method === "POST" && url.pathname === "/api/admin/libraries/family/faces") {
      const body = JSON.parse(String(init?.body)) as { enabled?: boolean; model?: string };
      world.admin.push(body);
      if (typeof world.faces === "number") return json({ error: "none" }, world.faces);
      world.faces = { ...world.faces, ...body };
      return json(world.faces);
    }
    world.reads.push(url.pathname + url.search);
    if (url.pathname === "/api/v1/session") return json({ setup: false, no_login: false, account: world.account });
    if (url.pathname === "/api/v1/libraries") {
      return json({ libraries: [{ library_id: "l", slug: "family", name: "Family", level: world.level, uploads: false, dated: 2, undated: 0, trashed: 0 }] });
    }
    if (url.pathname === "/api/v1/libraries/family/faces") return typeof world.faces === "number" ? json({ error: "none" }, world.faces) : json(world.faces);
    if (url.pathname === "/api/v1/libraries/family/people") return json({ people: world.people, more: false });
    if (url.pathname === "/api/v1/family") return json(world.family);
    if (url.pathname === "/api/v1/libraries/family/faces/queue") return json(world.queue);
    if (url.pathname === "/api/v1/libraries/family/assets") {
      const person = url.searchParams.get("person");
      return json({ items: person === null ? [] : (world.photos[person] ?? []), more: false });
    }
    if (url.pathname === "/api/v1/libraries/family/months") return json({ months: [] });
    if (url.pathname === "/api/v1/libraries/family/albums") return json({ albums: [] });
    if (url.pathname === "/api/v1/libraries/family/tags") return json({ tags: [] });
    if (url.pathname.startsWith("/api/v1/assets/")) {
      const id = decodeURIComponent(url.pathname.slice("/api/v1/assets/".length));
      const faces = world.assetFaces[id];
      return json({
        ...item(id),
        sort_ts: 1,
        imported_at: "2026-12-05T10:00:00Z",
        favorite: false,
        tags: [],
        albums: [],
        files: [],
        width: 4000,
        height: 3000,
        ...(faces === undefined ? {} : { faces }),
      });
    }
    return json({ error: "none" }, 404);
  });
}

/** The page at `at`, on `world`'s server; the outbox resends at once (no waiting between tries). */
export function openAt(world: World, at: string) {
  resetOutbox({ sleep: async () => {} });
  vi.stubGlobal("fetch", served(world));
  HTMLDialogElement.prototype.showModal ??= function (this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
  HTMLDialogElement.prototype.close ??= function (this: HTMLDialogElement) {
    this.removeAttribute("open");
  };
  vi.stubGlobal(
    "ResizeObserver",
    class {
      private callback: ResizeObserverCallback;
      constructor(callback: ResizeObserverCallback) {
        this.callback = callback;
      }
      observe(element: Element) {
        this.callback([{ target: element, contentRect: { width: 1000 } } as unknown as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
      unobserve() {}
      disconnect() {}
    },
  );
  Object.defineProperty(window, "innerHeight", { value: 800, configurable: true });
  const router = createAppRouter(createMemoryHistory({ initialEntries: [at] }));
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return { router, client };
}

/** A promise and the function that settles it: an answer the server holds back until the test lets it go. */
export function held(): { promise: Promise<void>; release: () => void } {
  let release = () => {};
  const promise = new Promise<void>((resolve) => {
    release = resolve;
  });
  return { promise, release };
}
