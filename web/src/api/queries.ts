// The query client, and the queries and changes every screen uses.
import {
  focusManager,
  type InfiniteData,
  keepPreviousData,
  MutationCache,
  QueryClient,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { opId } from "./opId.ts";
import { ApiError, getJson, onLoggedOut, sendJson } from "./client.ts";
import {
  access,
  albums,
  people,
  asset,
  backup,
  backupLook,
  backups,
  begun,
  collectAnswer,
  createdLibrary,
  jobs,
  moved,
  movedAssets,
  oneGroup,
  serverState,
  folderChosen,
  folderListing,
  trashPlan,
  watchSetting,
  watchState,
  migrateState,
  type MigrateState,
  ids,
  conversion,
  deviceCode,
  devices,
  family,
  faceQueue,
  facesState,
  namedPeople,
  flagged,
  groups,
  invitations,
  joinLook,
  libraries,
  managedAccounts,
  madeInvitation,
  months,
  oneAccount,
  oneCollectLink,
  oneInvitation,
  oneMember,
  resetLink,
  session,
  sharedAlbum,
  shownAlbums,
  submitted,
  tags,
  personPage,
  timelinePage,
  trashPage,
  waiting,
  withdrawnInvitation,
  signInStart,
  signInWaited,
  zoneNames,
  placesState,
  faceModels,
  searchModel,
  searchPage,
  searchState,
  similarAnswer,
  similarCleared,
  similarKept,
  similarPage,
  similarSettings,
  similarState,
  type CollectAnswer,
} from "./shapes.ts";
import type { DeviceCode, SignInStart, SignInWaited, Item, JobKind, Jobs, Months, Session, SimilarAnswer, SimilarPage, SimilarState, Submitted, TimelinePage, TrashPage, WatchState } from "./shapes.ts";

export function createQueryClient(): QueryClient {
  const client: QueryClient = new QueryClient({
    mutationCache: new MutationCache({
      // Signing in again has run out, or never was: what the page shows of it is old.
      onError: (error) => {
        if (error instanceof ApiError && error.code === "sign_in_again") void client.invalidateQueries({ queryKey: ["session"] });
      },
    }),
    defaultOptions: {
      queries: {
        networkMode: "always",
        refetchOnWindowFocus: true,
        staleTime: 0,
        retry: (count, error) => count < 1 && error instanceof ApiError && error.kind === "network",
      },
      mutations: { networkMode: "always", retry: false },
    },
  });
  return client;
}

/** Both a page becoming visible and the window's focus count. */
export function listenForFocus(): void {
  focusManager.setEventListener((handleFocus) => {
    const onVisibility = () => {
      if (document.visibilityState === "visible") handleFocus();
    };
    const onFocus = () => handleFocus();
    window.addEventListener("visibilitychange", onVisibility, false);
    window.addEventListener("focus", onFocus, false);
    return () => {
      window.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("focus", onFocus);
    };
  });
}

const nobody: Session = { setup: false, no_login: false };

/**
 * Empties every query but the session. A query a component is looking at is
 * reset rather than removed: the component would otherwise go on showing what
 * it last had, since removing a query tells nobody.
 */
function dropAllButSession(client: QueryClient) {
  const cache = client.getQueryCache();
  for (const query of cache.getAll()) {
    if (query.queryKey[0] === "session") continue;
    query.reset();
    if (query.getObserversCount() === 0) cache.remove(query);
  }
}

/** Nothing of the previous person stays: not on its way, not in a cache, not on the screen. */
export async function forgetEverything(client: QueryClient): Promise<void> {
  // The session first: whoever shows the rest is told there is nobody to show it to.
  await client.cancelQueries({ queryKey: ["session"] });
  // The sign-in service is the server's and not the person's: the login form offers it to whoever comes next.
  const service = client.getQueryData<Session>(["session"])?.sign_in;
  client.setQueryData<Session>(["session"], service === undefined ? nobody : { ...nobody, sign_in: service });
  dropAllButSession(client);
  client.getMutationCache().clear();
}

export function useLoggedOut(): void {
  const client = useQueryClient();
  useEffect(() => onLoggedOut(() => void forgetEverything(client)), [client]);
}

type Options = { enabled?: boolean };

const enc = encodeURIComponent;

// ---- reading ---------------------------------------------------------------

const STORAGE_AGAIN_MS = 15_000;

export function useSession({ enabled = true }: Options = {}) {
  const client = useQueryClient();
  return useQuery({
    queryKey: ["session"],
    enabled,
    // The line about the storage goes when the storage is back, without anybody doing a thing.
    refetchInterval: (query) => (query.state.data?.storage_away === true ? STORAGE_AGAIN_MS : false),
    queryFn: async () => {
      const seen = client.getQueryData<Session>(["session"])?.account?.account_id;
      const now = await getJson("/api/v1/session", session);
      if (seen !== undefined && seen !== now.account?.account_id) {
        dropAllButSession(client);
        // What is on the screen is read again, as the person now here.
        if (now.account) void client.refetchQueries({ type: "active", predicate: (query) => query.queryKey[0] !== "session" });
      }
      return now;
    },
  });
}

export function useLibraries({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["libraries"],
    enabled,
    queryFn: () => getJson("/api/v1/libraries", libraries),
    select: (answer) => answer.libraries,
  });
}

export function useTimeline(slug: string, undated: boolean, { enabled = true }: Options = {}) {
  return useInfiniteQuery({
    queryKey: ["timeline", slug, undated],
    enabled,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) => {
      const after = pageParam === undefined ? "" : `&after=${enc(pageParam)}`;
      return getJson(
        `/api/v1/libraries/${enc(slug)}/timeline?undated=${undated ? 1 : 0}&limit=240${after}`,
        timelinePage,
      );
    },
    getNextPageParam: (page) => (page.more ? page.next : undefined),
  });
}

/** The months of a library, newest first, with their counts. */
export function useMonths(slug: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["timeline", slug, "months"],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/months`, months),
    select: (answer) => answer.months,
  });
}

/** How long a month read stays fresh. The timeline mounts a month each time it scrolls back into the
 *  window around the viewport; reading a large month again each time would parse it again mid-scroll.
 *  A change made here invalidates the months at once, and a month on screen is read again on focus. */
export const MONTH_FRESH_MS = 5 * 60_000;

/** What reading one whole month is, for a hook or for client.prefetchQuery / ensureQueryData. */
export function monthQuery(slug: string, month: string) {
  return {
    staleTime: MONTH_FRESH_MS,
    refetchOnWindowFocus: "always" as const,
    queryKey: ["timeline", slug, "month", month] as ["timeline", string, "month", string],
    queryFn: async (): Promise<Item[]> => {
      const items: Item[] = [];
      let after = "";
      for (;;) {
        const page = await getJson(`/api/v1/libraries/${enc(slug)}/months/${enc(month)}?limit=500${after}`, timelinePage);
        items.push(...page.items);
        if (!page.more || page.next === undefined) return items;
        after = `&after=${enc(page.next)}`;
      }
    },
  };
}

/** Every item of one month, newest first: all its pages, read one after the other with limit=500. */
export function useMonth(slug: string, month: string, { enabled = true }: Options = {}) {
  return useQuery({ ...monthQuery(slug, month), enabled });
}

export function useTrash(slug: string, { enabled = true }: Options = {}) {
  return useInfiniteQuery({
    queryKey: ["trash", slug],
    enabled,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) => {
      const after = pageParam === undefined ? "" : `&after=${enc(pageParam)}`;
      return getJson(`/api/v1/libraries/${enc(slug)}/trash?limit=240${after}`, trashPage);
    },
    getNextPageParam: (page) => (page.more ? page.next : undefined),
  });
}

/**
 * `shared` is an album shown to an account that may hold no grant on its library: it is read by album id alone
 * (`/api/v1/albums/{id}/assets`), never through a library route, and its query key starts `shared-collection`.
 * The slug given with it is ignored.
 */
export type CollectionFilter = { album: string } | { tag: string } | { person: string; order?: "unsure" | undefined } | { favorite: true } | { undated: true } | { shared: string };

/** The query string of a filter: "album=…", "tag=…", "person=…" (encodeURIComponent; with `order`, the photos fotela is least sure of first), "favorite=1", "undated=1". */
export function filterQuery(filter: CollectionFilter): string {
  if ("shared" in filter) return "";
  if ("album" in filter) return `album=${enc(filter.album)}`;
  if ("tag" in filter) return `tag=${enc(filter.tag)}`;
  if ("person" in filter) return `person=${enc(filter.person)}${filter.order === undefined ? "" : `&order=${filter.order}`}`;
  if ("favorite" in filter) return "favorite=1";
  return "undated=1";
}

/** A stable part of a query key for a filter: ["album", id] | ["tag", name] | ["person", id] | ["favorite"] | ["undated"]. */
export function filterKey(filter: CollectionFilter): string[] {
  if ("shared" in filter) return ["shared", filter.shared];
  if ("album" in filter) return ["album", filter.album];
  if ("tag" in filter) return ["tag", filter.tag];
  if ("person" in filter) return ["person", filter.person, ...(filter.order === undefined ? [] : [filter.order])];
  if ("favorite" in filter) return ["favorite"];
  return ["undated"];
}

export function useAlbums(slug: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["albums", slug],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/albums`, albums),
    select: (answer) => answer.albums,
  });
}

/** The other enabled accounts, by name: whom an album can be shown to. */
export function usePeople({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["people"],
    enabled,
    queryFn: () => getJson("/api/v1/people", people),
    select: (answer) => answer.people,
  });
}

/** The albums shown to this account across libraries, by title. */
export function useShared({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["shared"],
    enabled,
    queryFn: () => getJson("/api/v1/shared", shownAlbums),
  });
}

/** Says the account has looked at what is shared with it: nothing is new after. */
export function useSharedSeen() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => sendJson("POST", "/api/v1/shared/seen", {}, null),
    onSuccess: () => client.invalidateQueries({ queryKey: ["shared"] }),
  });
}

/** Who has the library by a grant of their own. */
export function useLibraryAccess(slug: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["access", slug],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/access`, access),
  });
}

export function useChangeLibraryAccess(slug: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: { account_id: string; level: string | null } | { group_id: string; level: string | null }) =>
      sendJson("POST", `/api/v1/libraries/${enc(slug)}/access`, change, access),
    onSuccess: (answer) => {
      client.setQueryData(["access", slug], answer);
      return client.invalidateQueries({ queryKey: ["shared"] });
    },
  });
}

export function useLeaveLibrary() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (slug: string) => sendJson("POST", `/api/v1/libraries/${enc(slug)}/leave`, {}, null),
    onSuccess: () =>
      Promise.all([client.invalidateQueries({ queryKey: ["libraries"] }), client.invalidateQueries({ queryKey: ["shared"] })]),
  });
}

export function useLeaveAlbum() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (albumId: string) => sendJson("POST", `/api/v1/albums/${enc(albumId)}/leave`, {}, null),
    onSuccess: () => client.invalidateQueries({ queryKey: ["shared"] }),
  });
}

export function useMakeGroup() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ name, members }: { name: string; members: string[] }) =>
      sendJson("POST", "/api/admin/groups", { name, members }, oneGroup),
    onSuccess: () => client.invalidateQueries({ queryKey: ["groups"] }),
  });
}

export function useChangeGroup() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, name, members }: { id: string; name?: string; members?: string[] }) =>
      sendJson("POST", `/api/admin/groups/${enc(id)}`, {
        ...(name === undefined ? {} : { name }),
        ...(members === undefined ? {} : { members }),
      }, oneGroup),
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["groups"] }),
        client.invalidateQueries({ queryKey: ["access"] }),
        client.invalidateQueries({ queryKey: ["albums"] }),
      ]),
  });
}

export function useRemoveGroup() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => sendJson("POST", `/api/admin/groups/${enc(id)}/remove`, {}, null),
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["groups"] }),
        client.invalidateQueries({ queryKey: ["access"] }),
        client.invalidateQueries({ queryKey: ["albums"] }),
        client.invalidateQueries({ queryKey: ["invitations"] }),
      ]),
  });
}

/** One album shown to this account, by id alone. */
export function useSharedAlbum(albumId: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["shared", albumId],
    enabled,
    queryFn: () => getJson(`/api/v1/albums/${enc(albumId)}`, sharedAlbum),
  });
}

export function useTags(slug: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["tags", slug],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/tags`, tags),
    select: (answer) => answer.tags,
  });
}

/** The assets of an album, a tag, the favourites or the undated, dated newest first and then undated. */
export function useCollection(slug: string, filter: CollectionFilter, { enabled = true }: Options = {}) {
  return useInfiniteQuery({
    queryKey: "shared" in filter ? ["shared-collection", filter.shared] : ["collection", slug, ...filterKey(filter)],
    enabled,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }): Promise<TimelinePage> => {
      const after = pageParam === undefined ? "" : `&after=${enc(pageParam)}`;
      if ("shared" in filter) return getJson(`/api/v1/albums/${enc(filter.shared)}/assets?limit=240${after}`, timelinePage);
      return getJson(`/api/v1/libraries/${enc(slug)}/assets?${filterQuery(filter)}&limit=240${after}`, "person" in filter ? personPage : timelinePage);
    },
    getNextPageParam: (page) => (page.more ? page.next : undefined),
  });
}

/** Every id of a collection, in the order of its pages. */
export async function collectionIds(slug: string, filter: CollectionFilter): Promise<string[]> {
  if ("shared" in filter) return []; // a shared album has no selection
  const answer = await getJson(`/api/v1/libraries/${enc(slug)}/assets/ids?${filterQuery(filter)}`, ids);
  return answer.ids;
}

export function useAsset(id: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["asset", id],
    enabled,
    queryFn: () => getJson(`/api/v1/assets/${enc(id)}`, asset),
  });
}

/** What reading the account's own devices is, for a hook or for client.fetchQuery. */
export const devicesQuery = {
  queryKey: ["devices"] as const,
  queryFn: () => getJson("/api/v1/devices", devices),
};

export function useDevices({ enabled = true }: Options = {}) {
  return useQuery({
    ...devicesQuery,
    enabled,
    select: (answer) => answer.devices,
  });
}

export function useAccounts({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["accounts"],
    enabled,
    queryFn: () => getJson("/api/v1/accounts", managedAccounts),
    select: (answer) => answer.accounts,
  });
}

export function useInvitations({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["invitations"],
    enabled,
    queryFn: () => getJson("/api/v1/invitations", invitations),
    select: (answer) => answer.invitations,
  });
}

/** Not kept: the answer holds the token, which leaves the cache as soon as no panel shows it. */
export function useInvitation(linkId: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["invitation", linkId],
    enabled,
    gcTime: 0,
    staleTime: 0,
    queryFn: () => getJson(`/api/v1/invitations/${enc(linkId)}`, oneInvitation),
  });
}

export function useFamily({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["family"],
    enabled,
    queryFn: () => getJson("/api/v1/family", family),
  });
}

export function useGroups({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["groups"],
    enabled,
    queryFn: () => getJson("/api/v1/groups", groups),
    select: (answer) => answer.groups,
  });
}

export function useAccountDevices(accountId: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["account-devices", accountId],
    enabled,
    queryFn: () => getJson(`/api/v1/accounts/${enc(accountId)}/devices`, devices),
    select: (answer) => answer.devices,
  });
}

/** Only an administrator asks. It is read again every 2 s while a backup runs, and not otherwise. */
export function useBackup({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["backup"],
    enabled,
    queryFn: () => getJson("/api/backup", backup),
    refetchInterval: (query) => (query.state.data?.running !== undefined ? 2000 : false),
  });
}

/** Under ["backup"], so whatever reads the backup's state again reads these again too. The server reads the folder beside the request, so the page asks until it has. */
/** The server reads the folder again when it is asked for a list older than a minute, so one pruned elsewhere is gone within two. */
const BACKUPS_AGAIN = 45_000;

export function useBackups({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["backup", "list"],
    enabled,
    queryFn: () => getJson("/api/backup/backups", backups),
    refetchInterval: (query) => (query.state.data?.looking === true ? 1000 : BACKUPS_AGAIN),
  });
}

export function useBackupLook({ enabled = true }: Options = {}) {
  return useQuery({ queryKey: ["backup", "look"], enabled, queryFn: () => getJson("/api/backup/look", backupLook) });
}

/** The end of the job a person has read and put away, until the page is loaded again. */
export function useReadJob(): [string | null, (finished: string) => void] {
  const client = useQueryClient();
  const read = useQuery<string | null>({ queryKey: ["jobRead"], enabled: false, queryFn: () => null, initialData: null, gcTime: Infinity });
  return [read.data, (finished) => client.setQueryData(["jobRead"], finished)];
}

// ---- faces ---------------------------------------------------------------------
// Everything about faces is under ["faces", slug]: one invalidation reads it all again. A 404 means faces are not for
// this account (or this server has none): the page then shows nothing of them.

/** Whether the library finds faces, how far it has got, and the counts. With `poll`, read again every 3 s while faces are found. */
export function useFaces(slug: string, { enabled = true, poll = false }: Options & { poll?: boolean } = {}) {
  return useQuery({
    queryKey: ["faces", slug, "state"],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/faces`, facesState),
    refetchInterval: (query) => (poll && query.state.data?.progress.running === true ? 3000 : false),
  });
}

/** Whether faces are shown for this library to this account: the state answered, with faces on. */
export function useFacesOn(slug: string | undefined): boolean {
  return useFaces(slug ?? "", { enabled: slug !== undefined && slug !== "" }).data?.enabled === true;
}

/** The named people of a library, most faces first. */
export function usePersons(slug: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["faces", slug, "people"],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/people`, namedPeople),
    select: (answer) => answer.people,
  });
}

/** How often the queue is read again while the server makes its questions again from the latest answers. */
const QUEUE_CATCHING_UP = 400;

/** How often the queue is read again while faces are being found: as often as the progress is. */
const QUEUE_FINDING = 3000;

/**
 * What to ask next: suggestions, groups, and decisions that match no face any more. Read again every
 * {@link QUEUE_CATCHING_UP} ms while it is not `current`, so that what an answer tells the server (a "no" that rules
 * out faces like it) shows within a moment; every {@link QUEUE_FINDING} ms while faces are being found (`finding`, the
 * progress's `running`), so that questions about them show as they are found, and once more when finding ends.
 */
export function useFaceQueue(slug: string, { enabled = true, finding = false }: Options & { finding?: boolean } = {}) {
  const client = useQueryClient();
  const wasFinding = useRef(finding);
  useEffect(() => {
    if (wasFinding.current && !finding) void client.invalidateQueries({ queryKey: ["faces", slug, "queue"] });
    wasFinding.current = finding;
  }, [client, slug, finding]);
  return useQuery({
    queryKey: ["faces", slug, "queue"],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/faces/queue?limit=50`, faceQueue),
    refetchInterval: (query) => (query.state.data?.current === false ? QUEUE_CATCHING_UP : finding ? QUEUE_FINDING : false),
  });
}

export type FacesChange = { slug: string; enabled: boolean };

/** An administrator turns faces on or off for a library. */
export function useSetFaces() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ slug, ...body }: FacesChange) => sendJson("POST", `/api/admin/libraries/${enc(slug)}/faces`, body, facesState),
    onSuccess: (answer, { slug }) => {
      if (answer !== null) client.setQueryData(["faces", slug, "state"], answer);
      return client.invalidateQueries({ queryKey: ["faces", slug] });
    },
  });
}

// ---- the administrator's console ----------------------------------------------

/**
 * What `serve` holds about itself, its listening, the computer's resources and its libraries' counts. Only an
 * administrator asks; `every` reads it again that many milliseconds apart.
 */
export function useServerState({ enabled = true, every }: Options & { every?: number } = {}) {
  return useQuery({
    queryKey: ["admin", "server"],
    enabled,
    refetchInterval: every ?? false,
    queryFn: () => getJson("/api/admin/server", serverState),
  });
}

/** A setting that whoever runs the server can fix (`[fixed]` in `config.toml`); `computer` hides the computer's figures. */
export type Fixable = "listen" | "backup" | "search" | "faces" | "places" | "folders" | "libraries" | "computer";

/** Whether `setting` is fixed: read when the server starts, so its state already read is enough. */
export function useIsFixed(setting: Fixable, { enabled = true }: Options = {}): boolean {
  return (
    useQuery({
      queryKey: ["admin", "server"],
      enabled,
      staleTime: Infinity,
      queryFn: () => getJson("/api/admin/server", serverState),
      select: (state) => state.fixed.includes(setting),
    }).data === true
  );
}

/** Whether the server's libraries are encrypted, which is decided when its data directory is made. Only an administrator asks. */
export function useIsEncrypted({ enabled = true }: Options = {}): boolean {
  return (
    useQuery({
      queryKey: ["admin", "server"],
      enabled,
      staleTime: Infinity,
      queryFn: () => getJson("/api/admin/server", serverState),
      select: (state) => state.mode === "encrypted",
    }).data === true
  );
}

/**
 * Whether this page may open the system's folder dialog: it is open on the computer the server runs on, and that
 * computer has one. It does not change while the page is open, so the server's state already read is enough.
 */
export function useFolderDialogHere(): boolean {
  const here = useQuery({
    queryKey: ["admin", "server"],
    staleTime: Infinity,
    queryFn: () => getJson("/api/admin/server", serverState),
    select: (state) => state.folder_dialog,
  });
  return here.data === true && LOOPBACK.test(location.hostname);
}

// The server checks the request's `Origin`; a proxy on the server's computer may still give the GET a loopback `Host`.
const LOOPBACK = /^(localhost|127(\.\d{1,3}){3}|\[::1\])$/i;

/** The room on the disk a folder is on, or would be on; asked only of an absolute path. */
export function useFreeRoom(path: string) {
  const asked = /^(\/|\\\\|[A-Za-z]:[\\/])/.test(path);
  const listing = useQuery({
    queryKey: ["admin", "room", path],
    gcTime: 0,
    enabled: asked,
    queryFn: () => getJson(`/api/admin/folders?path=${encodeURIComponent(path)}`, folderListing),
  });
  return asked ? listing.data?.free : undefined;
}

/** The subfolders of `path` on the server (or of where it starts, without one), for the folder browser. */
export function useFolders(path: string | undefined) {
  return useQuery({
    queryKey: ["admin", "folders", path ?? ""],
    gcTime: 0,
    placeholderData: keepPreviousData,
    queryFn: () =>
      getJson(path === undefined ? "/api/admin/folders" : `/api/admin/folders?path=${encodeURIComponent(path)}`, folderListing),
  });
}

/**
 * Opens the system's folder dialog on the computer the server runs on; the answer is the folder chosen, or null.
 * Aborting the request closes the dialog.
 */
export function useFolderDialog() {
  return useMutation({
    gcTime: 0,
    mutationFn: ({ signal, ...asked }: { prompt: string; start?: string; signal: AbortSignal }) =>
      sendJson("POST", "/api/admin/folder-dialog", asked, folderChosen, { signal }),
  });
}

const JOB_KINDS: JobKind[] = ["backup", "scan", "verify", "trash", "download", "look", "put_back", "copy"];

/** Whether a job ended between the two answers: the last of some kind has a new end. */
export function jobEnded(before: Jobs, now: Jobs): boolean {
  return JOB_KINDS.some((kind) => now.last[kind] !== undefined && now.last[kind]?.finished !== before.last[kind]?.finished);
}

/** What a job may have changed: the counts, the trash, the libraries and their photos. */
function refreshAfterJob(client: QueryClient): void {
  for (const queryKey of [["admin", "server"], ["admin", "trash"], ["libraries"], ["backup"], ["watch"], ["timeline"], ["trash"], ["collection"]]) {
    void client.invalidateQueries({ queryKey });
  }
}

/**
 * The job that runs, the one beside it and how the last of each kind ended. It is read again every 2 s
 * while either runs, and not otherwise. A job that has ended since the last reading (a short one may begin and end
 * between two) has what it changed read again.
 */
export function useJobs({ enabled = true }: Options = {}) {
  const client = useQueryClient();
  return useQuery({
    queryKey: ["admin", "jobs"],
    enabled,
    queryFn: async () => {
      const before = client.getQueryData<Jobs>(["admin", "jobs"]);
      const now = await getJson("/api/admin/jobs", jobs);
      if (before !== undefined && jobEnded(before, now)) refreshAfterJob(client);
      return now;
    },
    refetchInterval: (query) => (query.state.data?.running !== undefined || query.state.data?.beside !== undefined ? 2000 : false),
  });
}

/**
 * The move from another service: read every second while one runs, and not otherwise. An import that has
 * ended since the last reading has what it changed read again, as a job does.
 */
export function useMoving({ enabled = true }: Options = {}) {
  const client = useQueryClient();
  return useQuery({
    queryKey: ["admin", "migrate"],
    enabled,
    queryFn: async () => {
      const before = client.getQueryData<MigrateState>(["admin", "migrate"]);
      const now = await getJson("/api/admin/migrate", migrateState);
      if (before !== undefined && now.last?.apply === true && (now.last.run !== before.last?.run || now.last.finished !== before.last.finished)) refreshAfterJob(client);
      return now;
    },
    refetchInterval: (query) => (query.state.data?.running !== undefined ? 1000 : false),
  });
}

/** The watched folders and how each is doing; `again` says, from the last answer, how soon to read them again. */
export function useWatch({ enabled = true, again }: Options & { again?: (state: WatchState | undefined) => number | false } = {}) {
  return useQuery({
    queryKey: ["watch"],
    enabled,
    refetchInterval: (query) => (again === undefined ? false : again(query.state.data)),
    queryFn: () => getJson("/api/watch", watchState),
  });
}

/** What emptying the trash would remove now, per library. */
export function useTrashPlan({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["admin", "trash"],
    enabled,
    queryFn: () => getJson("/api/admin/trash", trashPlan),
  });
}

export function useZoneNames({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["zones"],
    enabled,
    staleTime: Infinity,
    queryFn: () => getJson("/api/time-zones", zoneNames),
    select: (answer) => answer.zones,
  });
}

export function useFlagged(slug: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["flagged", slug],
    enabled,
    queryFn: () => getJson(`/api/libraries/${enc(slug)}/time-zone`, flagged),
  });
}

// ---- changing --------------------------------------------------------------
// A mutation that carries a password has gcTime 0, so that it is not kept.

function useStartOver() {
  const client = useQueryClient();
  return async () => {
    dropAllButSession(client);
    await client.invalidateQueries({ queryKey: ["session"] });
    // What is on the screen now (accounts being set up happens on the timeline) was emptied above.
    void client.refetchQueries({ type: "active", predicate: (query) => query.queryKey[0] !== "session" });
  };
}

export function useLogIn() {
  const startOver = useStartOver();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: { login: string; password: string }) =>
      sendJson("POST", "/api/v1/session", body, null),
    onSuccess: startOver,
  });
}

/** What a sign-in with a phone does once the wait answers 200: the same as a password's. */
export function useAfterSignIn() {
  return useStartOver();
}

// Plain calls, not queries: the secret must not sit in the query cache.
export function startSignIn(signal?: AbortSignal) {
  return sendJson("POST", "/api/v1/sign-in", {}, signInStart, { signal }) as Promise<SignInStart>;
}

/** Held by the server for up to 25 s: `account` when signed in, else `state` "waiting". */
export function waitSignIn(secret: string, signal?: AbortSignal) {
  return sendJson("POST", "/api/v1/sign-in/wait", { secret }, signInWaited, { signal }) as Promise<SignInWaited>;
}

export function cancelSignIn(secret: string) {
  return sendJson("POST", "/api/v1/sign-in/cancel", { secret }, null);
}

export function useLogOut() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => sendJson("DELETE", "/api/v1/session", {}, null),
    onSettled: () => forgetEverything(client),
  });
}

export function useSetUp() {
  const startOver = useStartOver();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: { login: string; name: string; password: string }) =>
      sendJson("POST", "/api/setup", body, null),
    onSuccess: startOver,
  });
}

export function useChangePassword() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: { current: string; new: string }) =>
      sendJson("POST", "/api/v1/account/password", body, null),
    onSuccess: () => client.invalidateQueries({ queryKey: ["devices"] }),
  });
}

// The server keeps one code per account, and a cancel ends whichever that is. So these are sent one at a time, in the
// order they were asked for: a cancel that arrived late would end the code made after it.
let codeTurn: Promise<unknown> = Promise.resolve();
function inTurn<T>(ask: () => Promise<T>): Promise<T> {
  const answer = codeTurn.then(ask);
  codeTurn = answer.catch(() => {});
  return answer;
}

// Plain calls, not queries: the code must not sit in the query cache.
/** A one-time code that logs a phone in as this account. It replaces the code the account had. */
export function makeDeviceCode() {
  return inTurn(() => sendJson("POST", "/api/v1/devices/code", {}, deviceCode) as Promise<DeviceCode>);
}

/** Ends the account's code, when it has one; sent also while the page is being closed. */
export function cancelDeviceCode() {
  return inTurn(() => sendJson("POST", "/api/v1/devices/code/cancel", {}, null, { keepalive: true }));
}

export function useRevokeDevice() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => sendJson("DELETE", `/api/v1/devices/${enc(id)}`, {}, null),
    onSuccess: () => client.invalidateQueries({ queryKey: ["devices"] }),
  });
}

export function useStartBackup() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => sendJson("POST", "/api/backup/start", {}, null),
    onSuccess: () => Promise.all([["backup"], ["admin", "jobs"]].map((queryKey) => client.invalidateQueries({ queryKey }))),
  });
}

export type BackupFolder = { dir: string; external: boolean; password: string; backup_password?: string };

export function useSetBackupFolder() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: BackupFolder) => sendJson("POST", "/api/backup/folder", body, backup),
    onSuccess: (answer) => {
      if (answer !== null) client.setQueryData(["backup"], answer);
      return client.invalidateQueries({ queryKey: ["backup"] });
    },
  });
}

/** A job begins (202); the poller then follows it. */
function useStartJob<Body>(path: (body: Body) => string, body: (asked: Body) => unknown) {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (asked: Body) => sendJson("POST", path(asked), body(asked), begun),
    onSuccess: () => client.invalidateQueries({ queryKey: ["admin", "jobs"] }),
  });
}

export function useScan() {
  return useStartJob(
    ({ slug }: { slug: string; full: boolean; accept_empty: boolean }) => `/api/admin/libraries/${enc(slug)}/scan`,
    ({ full, accept_empty }) => ({ full, accept_empty }),
  );
}

export function useVerify() {
  return useStartJob(
    () => "/api/admin/verify",
    (full: boolean) => ({ full }),
  );
}

/** Looks for what is missing or damaged; with `full` every file is read. */
export function useLook() {
  return useStartJob(
    () => "/api/backup/look",
    (full: boolean) => ({ full }),
  );
}

export function usePutBack() {
  return useStartJob(
    () => "/api/backup/put-back",
    (look_id: string) => ({ look_id }),
  );
}

export type BackupStorage = { endpoint: string; region: string; bucket: string; folder: string; key_id: string; secret: string };
export type BackupCopy = { backup_id: string; dir: string; external_dir?: string; password: string; storage?: BackupStorage };

export function useCopyBackup() {
  return useStartJob(
    () => "/api/backup/copy",
    (asked: BackupCopy) => asked,
  );
}

export function useEmptyTrash() {
  return useStartJob(
    () => "/api/admin/trash/empty",
    (password: string) => ({ password }),
  );
}

export type NewLibrary = { slug: string; name?: string; external_root?: string };

export function useCreateLibrary() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: NewLibrary) => sendJson("POST", "/api/admin/libraries", body, createdLibrary),
    onSuccess: () =>
      Promise.all([["admin", "server"], ["libraries"], ["backup"]].map((queryKey) => client.invalidateQueries({ queryKey }))),
  });
}

export type WatchChange =
  | { action: "add"; dir: string; library: string; delete_after_import: boolean; password?: string }
  | { action: "change"; dir: string; delete_after_import: boolean; password?: string }
  | { action: "remove"; dir: string };

/** One change to the watched folders; the list is read again after it. */
export function useChangeWatch() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: ({ action, ...body }: WatchChange) =>
      sendJson("POST", action === "add" ? "/api/admin/watch" : `/api/admin/watch/${action}`, body, action === "remove" ? null : watchSetting),
    onSuccess: () => client.invalidateQueries({ queryKey: ["watch"] }),
  });
}

export type Listening = { listen: string; origins: string[]; trust_proxy: string[]; password: string; share_listen?: string | null; share_origins?: string[] };

/** Where the server listens. Nothing is read again after it: the page leaves for the origin answered. */
export function useChangeListening() {
  return useMutation({
    gcTime: 0,
    mutationFn: (body: Listening) => sendJson("POST", "/api/admin/listen", body, moved),
  });
}

/** Keeps the change of where the server listens that waits, from the new address (204). */
export function useKeepListening() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: () => sendJson("POST", "/api/admin/listen/confirm", {}, null),
    onSuccess: () => client.invalidateQueries({ queryKey: ["admin", "server"] }),
  });
}

/** `current`: the asking administrator's own password, needed to set a password and to make an administrator. */
export type AccountChange = {
  current?: string;
  name?: string;
  role?: string;
  disabled?: boolean;
  password?: string;
  grants?: { library: string; level: string }[];
  ends?: string | null;
};

export function useChangeAccount() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: ({ id, ...fields }: { id: string } & AccountChange) =>
      sendJson("POST", `/api/v1/accounts/${enc(id)}`, fields, oneAccount),
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["accounts"] }),
        client.invalidateQueries({ queryKey: ["family"] }),
        client.invalidateQueries({ queryKey: ["libraries"] }),
      ]),
  });
}

export function useRemoveAccount() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ id, new_owners }: { id: string; new_owners?: { library: string; account_id: string }[] }) =>
      sendJson("POST", `/api/v1/accounts/${enc(id)}/remove`, new_owners ? { new_owners } : {}, oneAccount),
    onSuccess: (_answer, { id }) =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["accounts"] }),
        client.invalidateQueries({ queryKey: ["libraries"] }),
        client.invalidateQueries({ queryKey: ["family"] }),
        client.invalidateQueries({ queryKey: ["account-devices", id] }),
      ]),
  });
}

export type InvitationRequest = {
  name: string;
  role: string;
  grants?: { library: string; level: string }[];
  groups?: string[];
  own_library?: boolean;
  ends?: string;
  account_ends?: string;
  relation?: { kind: string; of: string };
  /** The asking administrator's own password, needed to invite an administrator. */
  current?: string;
};

/** The answer holds the token, shown once. */
export function useMakeInvitation() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: InvitationRequest) => sendJson("POST", "/api/v1/invitations", body, madeInvitation),
    onSuccess: () => client.invalidateQueries({ queryKey: ["invitations"] }),
  });
}

export function useWithdrawInvitation() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (linkId: string) => sendJson("POST", `/api/v1/invitations/${enc(linkId)}/remove`, {}, withdrawnInvitation),
    onSuccess: (_answer, linkId) => {
      client.removeQueries({ queryKey: ["invitation", linkId] });
      return client.invalidateQueries({ queryKey: ["invitations"] });
    },
  });
}

/** The answer holds the token, shown once. */
export function useMakeResetLink() {
  return useMutation({
    gcTime: 0,
    mutationFn: ({ accountId, ...own }: { accountId: string; current?: string }) =>
      sendJson("POST", `/api/v1/accounts/${enc(accountId)}/reset`, own, resetLink),
  });
}

export function useRevokeAccountDevice(accountId: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (deviceId: string) =>
      sendJson("POST", `/api/v1/accounts/${enc(accountId)}/devices/${enc(deviceId)}/remove`, {}, null),
    onSuccess: () => client.invalidateQueries({ queryKey: ["account-devices", accountId] }),
  });
}

export function useOwnName() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (name: string) => sendJson("POST", "/api/v1/account/name", { name }, oneAccount),
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["session"] }),
        client.invalidateQueries({ queryKey: ["accounts"] }),
        client.invalidateQueries({ queryKey: ["family"] }),
      ]),
  });
}

export function useLookUpInvitation() {
  return useMutation({
    gcTime: 0,
    mutationFn: (token: string) => sendJson("POST", "/api/join/look", { token }, joinLook),
  });
}

/** The answer (201) has opened a session, as a login does. */
export function useJoin() {
  const startOver = useStartOver();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: { token: string; login: string; name: string; password: string }) =>
      sendJson("POST", "/api/join", body, null),
    onSuccess: startOver,
  });
}

export function useLookUpReset() {
  return useMutation({
    gcTime: 0,
    mutationFn: (token: string) => sendJson("POST", "/api/reset/look", { token }, null),
  });
}

export function useReset() {
  return useMutation({
    gcTime: 0,
    mutationFn: (body: { token: string; password: string }) => sendJson("POST", "/api/reset", body, null),
  });
}

export type ZoneRequest = { zone: string; from: string | null; to: string | null };

export function usePreviewZone(slug: string) {
  return useMutation({
    mutationFn: (body: ZoneRequest) =>
      sendJson("POST", `/api/libraries/${enc(slug)}/time-zone`, { ...body, apply: false }, conversion),
  });
}

export function useApplyZone(slug: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: ZoneRequest) =>
      sendJson("POST", `/api/libraries/${enc(slug)}/time-zone`, { ...body, apply: true }, conversion),
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["libraries"] }),
        client.invalidateQueries({ queryKey: ["flagged", slug] }),
        client.invalidateQueries({ queryKey: ["timeline", slug] }),
      ]),
  });
}

/** One `asset.trash` or `asset.restore` of one asset. The `op_id` is made at the press and kept until it succeeds, so that a retry is the same operation. */
function useTrashOp(slug: string, op: "asset.trash" | "asset.restore") {
  const client = useQueryClient();
  const pending = useRef<{ asset: string; id: string } | null>(null);
  return useMutation({
    mutationFn: (asset: string) => {
      if (pending.current === null || pending.current.asset !== asset) pending.current = { asset, id: opId() };
      return sendJson(
        "POST",
        `/api/v1/libraries/${enc(slug)}/ops`,
        { op_id: pending.current.id, op, args: { assets: [asset] } },
        submitted,
      );
    },
    // Nothing here is waited for: the screen goes on at once.
    onSuccess: (_answer, asset) => {
      pending.current = null;
      const trashed = op === "asset.trash";
      // Out of the pages that are there, so that they need not all be read again before it shows.
      const without = <T extends { items: { id: string }[] }>(data: InfiniteData<T> | undefined) =>
        data && { ...data, pages: data.pages.map((page) => ({ ...page, items: page.items.filter((item) => item.id !== asset) })) };
      if (trashed) {
        // Three shapes live under ["timeline", slug]: the infinite timeline, a month (Item[]) and the months list.
        const isInfinite = (data: unknown): data is InfiniteData<TimelinePage> =>
          typeof data === "object" && data !== null && Array.isArray((data as { pages?: unknown }).pages);
        const isMonths = (data: unknown): data is Months =>
          typeof data === "object" && data !== null && Array.isArray((data as { months?: unknown }).months);
        let captured: string | undefined;
        for (const [, data] of client.getQueriesData<unknown>({ queryKey: ["timeline", slug] })) {
          const found = Array.isArray(data)
            ? (data as Item[]).find((item) => item.id === asset)
            : isInfinite(data)
              ? data.pages.flatMap((page) => page.items).find((item) => item.id === asset)
              : undefined;
          if (found !== undefined) {
            captured = found.captured;
            break;
          }
        }
        const month = captured?.slice(0, 7);
        client.setQueriesData<unknown>({ queryKey: ["timeline", slug] }, (data: unknown) => {
          if (Array.isArray(data)) return (data as Item[]).filter((item) => item.id !== asset);
          if (isInfinite(data)) return without(data);
          if (isMonths(data) && month !== undefined) {
            return { ...data, months: data.months.map((m) => (m.month === month ? { ...m, count: Math.max(0, m.count - 1) } : m)) };
          }
          return data;
        });
        // And out of the collections that hold it (the favourites, an album, a tag), which are read again when next shown.
        client.setQueriesData<InfiniteData<TimelinePage>>({ queryKey: ["collection", slug] }, without);
        void client.invalidateQueries({ queryKey: ["collection", slug], refetchType: "none" });
      }
      else client.setQueryData<InfiniteData<TrashPage>>(["trash", slug], without);
      void client.invalidateQueries({ queryKey: ["timeline", slug], refetchType: trashed ? "none" : "active" });
      void client.invalidateQueries({ queryKey: ["libraries"] });
      void client.invalidateQueries({ queryKey: ["trash", slug] });
      void client.invalidateQueries({ queryKey: ["asset", asset] });
    },
  });
}

export function useMoveToTrash(slug: string) {
  return useTrashOp(slug, "asset.trash");
}

export function useRestore(slug: string) {
  return useTrashOp(slug, "asset.restore");
}

/** After a change to `slug`: what a reload would show. Invalidates ["timeline", slug], ["collection", slug],
 *  ["albums", slug], ["tags", slug], ["trash", slug], ["faces", slug], ["similar", slug], ["libraries"] and every ["asset", …]. */
export async function refreshAfterChange(client: QueryClient, slug: string): Promise<void> {
  await Promise.all(
    [["timeline", slug], ["collection", slug], ["albums", slug], ["tags", slug], ["trash", slug], ["faces", slug], ["similar", slug], ["libraries"], ["asset"]].map(
      (queryKey) => client.invalidateQueries({ queryKey }),
    ),
  );
}

export type OneOp = { op: string; args: Record<string, unknown> };

/** One operation through /ops. Its op_id is made when it is first sent and kept for as long as the same
 *  operation (same op and args) is sent again without success, so a retry is the same operation. */
export function useOp(slug: string) {
  const client = useQueryClient();
  const pending = useRef<{ key: string; id: string } | null>(null);
  return useMutation<Submitted | null, ApiError, OneOp>({
    mutationFn: ({ op, args }) => {
      const key = JSON.stringify([op, args]);
      if (pending.current === null || pending.current.key !== key) pending.current = { key, id: opId() };
      return sendJson("POST", `/api/v1/libraries/${enc(slug)}/ops`, { op_id: pending.current.id, op, args }, submitted);
    },
    onSuccess: () => {
      pending.current = null;
      return refreshAfterChange(client, slug);
    },
  });
}

/** The address of a member's picture; `version` changes it when the picture may have changed (the server ignores it). */
export function memberPicture(memberId: string, size = 160, version?: number): string {
  return `/api/v1/members/${enc(memberId)}/picture?size=${size}${version === undefined ? "" : `&v=${version}`}`;
}

/** `POST /api/v1/family/members`: a member without an account. */
export function useMakeMember() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (body: { name: string; gender?: "female" | "male" }) => sendJson("POST", "/api/v1/family/members", body, oneMember),
    onSuccess: () => client.invalidateQueries({ queryKey: ["family"] }),
  });
}

/** `POST /api/v1/family/members/{id}` with only the fields given; a name, a picture or who may rename shows in people and the sidebar too. */
export function useChangeMember() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({
      id,
      ...fields
    }: {
      id: string;
      name?: string;
      gender?: "female" | "male" | null;
      memorial?: boolean;
      rename_self?: boolean;
      picture?: { library_id: string; asset_id: string; box: number[] } | null;
    }) => sendJson("POST", `/api/v1/family/members/${enc(id)}`, fields, oneMember),
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: ["family"] }),
        client.invalidateQueries({ queryKey: ["faces"] }),
        client.invalidateQueries({ queryKey: ["session"] }),
      ]),
  });
}

/** `POST /api/v1/family/members/{id}/remove`: the member and their facts; persons linked to them stay, unlinked. */
export function useRemoveMember() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => sendJson("POST", `/api/v1/family/members/${enc(id)}/remove`, {}, null),
    onSuccess: () => Promise.all([client.invalidateQueries({ queryKey: ["family"] }), client.invalidateQueries({ queryKey: ["faces"] })]),
  });
}

/** `POST /api/v1/family/relations`: say a fact, or take it back with `remove`; either end may be `"me"`. The answer is the family. */
export function useRelate() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ kind, a, b, remove }: { kind: "parent" | "partner" | "sibling" | "friend" | "relative"; a: string; b: string; remove?: boolean }) =>
      sendJson("POST", "/api/v1/family/relations", remove === true ? { kind, a, b, remove: true } : { kind, a, b }, family),
    onSuccess: (answer) => {
      client.setQueryData(["family"], answer);
      return Promise.all([client.invalidateQueries({ queryKey: ["faces"] }), client.invalidateQueries({ queryKey: ["accounts"] })]);
    },
  });
}

/** `POST /api/v1/family/me`: the account's own member, made when it has none. The answer is the family, with `me`. */
export function useOwnMember() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: () => sendJson("POST", "/api/v1/family/me", {}, family),
    onSuccess: (answer) => {
      client.setQueryData(["family"], answer);
    },
  });
}

/** Not kept: the answer holds the token, which leaves the cache as soon as no panel shows it. A 404 (no link) answers null. */
export function useCollect(albumId: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["collect", albumId],
    enabled,
    gcTime: 0,
    staleTime: 0,
    queryFn: async () => {
      try {
        return await getJson(`/api/v1/albums/${enc(albumId)}/collect`, collectAnswer);
      } catch (error) {
        if (error instanceof ApiError && error.status === 404) return null;
        throw error;
      }
    },
  });
}

/** Makes the album's collect link; the answer holds the token and goes into the cache. */
export function useMakeCollect(albumId: string) {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: { ends?: string | null; review?: boolean; guests_see?: boolean }) =>
      sendJson("POST", `/api/v1/albums/${enc(albumId)}/collect`, body, collectAnswer),
    onSuccess: (answer) => {
      client.setQueryData(["collect", albumId], answer);
      return client.invalidateQueries({ queryKey: ["collect", albumId] });
    },
  });
}

/** Changes the link; the cached link is replaced and the token and share origin stay. */
export function useChangeCollect(albumId: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ linkId, ...fields }: { linkId: string; ends?: string | null; on?: boolean; review?: boolean; guests_see?: boolean }) =>
      sendJson("POST", `/api/v1/albums/${enc(albumId)}/collect/${enc(linkId)}`, fields, oneCollectLink),
    onSuccess: (answer) => {
      client.setQueryData<CollectAnswer | null>(["collect", albumId], (old) => (old && answer ? { ...old, link: answer.link } : old));
    },
  });
}

/** Removes the link; the cache then says there is none. */
export function useRemoveCollect(albumId: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (linkId: string) => sendJson("POST", `/api/v1/albums/${enc(albumId)}/collect/${enc(linkId)}/remove`, {}, null),
    onSuccess: () => {
      client.setQueryData(["collect", albumId], null);
    },
  });
}

/** The files guests added that wait for a writer, oldest first. */
export function useWaiting(albumId: string, { enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["waiting", albumId],
    enabled,
    queryFn: () => getJson(`/api/v1/albums/${enc(albumId)}/waiting`, waiting),
  });
}

function useMoveWaiting(slug: string, albumId: string, route: "let-in" | "leave-out") {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (ids: string[]) => sendJson("POST", `/api/v1/albums/${enc(albumId)}/waiting/${route}`, { assets: ids }, movedAssets),
    onSuccess: async () => {
      await Promise.all([client.invalidateQueries({ queryKey: ["waiting", albumId] }), refreshAfterChange(client, slug)]);
    },
  });
}

/** Lets waiting files into the album. */
export function useLetIn(slug: string, albumId: string) {
  return useMoveWaiting(slug, albumId, "let-in");
}

/** Leaves waiting files out of the album. */
export function useLeaveOut(slug: string, albumId: string) {
  return useMoveWaiting(slug, albumId, "leave-out");
}

/** The address a guest opens: the token only in the fragment, on the share origin when there is one. */
export function collectAddress(answer: { token: string; share_origin?: string }): string {
  return `${answer.share_origin ?? window.location.origin}/c#${answer.token}`;
}

// ---- search -------------------------------------------------------------------

/** What a search keeps to besides its words: days `YYYY-MM-DD` in the photo's own time, a person, favourites. */
export type SearchFilters = { from?: string; to?: string; person?: string; favorite?: boolean };

/** How many photos a page of results holds: the most the server counts as likely matches, so they come at once. */
export const SEARCH_PAGE = 60;

/** Whether search can be used in a library and how far its photos are; read again while photos are given their vectors or a switch goes. */
export function useSearchState(slug: string, { enabled = true, poll = false }: Options & { poll?: boolean } = {}) {
  return useQuery({
    queryKey: ["search", slug, "state"],
    enabled,
    queryFn: () => getJson(`/api/v1/libraries/${enc(slug)}/search/state`, searchState),
    refetchInterval: (query) => {
      const state = query.state.data;
      return poll && (state?.progress.running === true || state?.switch !== undefined || state?.checking === true) ? 5000 : false;
    },
  });
}

/** The photos nearest to `words`, page by page; nothing is asked for empty words. */
export function useSearch(slug: string, words: string, filters: SearchFilters, { enabled = true }: Options = {}) {
  const q = words.trim();
  return useInfiniteQuery({
    queryKey: ["search", slug, "results", q, filters],
    enabled: enabled && q !== "",
    initialPageParam: undefined as string | undefined,
    // A search is asked again only when its words or filters change.
    staleTime: Infinity,
    retry: false,
    queryFn: ({ pageParam }) => {
      const query = new URLSearchParams({ q, size: String(SEARCH_PAGE) });
      if (filters.from !== undefined) query.set("from", filters.from);
      if (filters.to !== undefined) query.set("to", filters.to);
      if (filters.person !== undefined) query.set("person", filters.person);
      if (filters.favorite === true) query.set("favorite", "1");
      if (pageParam !== undefined) query.set("after", pageParam);
      return getJson(`/api/v1/libraries/${enc(slug)}/search?${query.toString()}`, searchPage);
    },
    getNextPageParam: (page) => (page.more ? page.next : undefined),
  });
}

/**
 * The administrator's view of search: the models, the one chosen, a switch, the speed, where the helper runs.
 * `follow` is off where only whether search can be used is said, on every page.
 */
export function useSearchModel({ enabled = true, follow = true }: Options & { follow?: boolean } = {}) {
  return useQuery({
    queryKey: ["admin", "search"],
    enabled,
    queryFn: () => getJson("/api/admin/search/model", searchModel),
    // A download's or a switch's progress, and a check under way or about to be, are read again.
    refetchInterval: (query) => {
      const model = query.state.data;
      return follow && model !== undefined && (model.download !== undefined || model.switch !== undefined || model.checking === true) ? 3000 : false;
    },
  });
}

/** The search changes of the console; each answers the administrator's view again. */
function useSearchChange<B>(path: string) {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: B) => sendJson("POST", path, body, searchModel),
    onSuccess: (answer) => {
      if (answer !== null) client.setQueryData(["admin", "search"], answer);
      return client.invalidateQueries({ queryKey: ["search"] });
    },
  });
}

export const useSetSearchSpeed = () => useSearchChange<{ speed: string }>("/api/admin/search/indexing");
export const useChooseSearchModel = () => useSearchChange<{ model: string }>("/api/admin/search/model");
export const useRemoveSearchPack = () => useSearchChange<{ model: string }>("/api/admin/search/packs/remove");
export const useCancelSearchDownload = () => useSearchChange<Record<string, never>>("/api/admin/search/download/cancel");
export type HelperPlace = { password: string; where: "this" } | { password: string; address: string; code: string };
export const usePlaceSearchHelper = () => useSearchChange<HelperPlace>("/api/admin/search/helper");

// ---- the face model ------------------------------------------------------------

/** The administrator's view of the face models; read again while a download or the check at start runs, or photos are looked at. */
export function useFaceModels({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["admin", "faces"],
    enabled,
    queryFn: () => getJson("/api/admin/faces", faceModels),
    refetchInterval: (query) => {
      const state = query.state.data;
      if (state === undefined) return false;
      if (state.download !== undefined || state.checking) return 1000;
      return state.libraries.some((one) => one.progress.running) ? 3000 : false;
    },
  });
}

/** A change of the face models; each answers the administrator's view again. */
function useFaceModelChange<B>(path: string) {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: B) => sendJson("POST", path, body, faceModels),
    onSuccess: (answer) => {
      if (answer !== null) client.setQueryData(["admin", "faces"], answer);
      return client.invalidateQueries({ queryKey: ["faces"] });
    },
    // A choice that stopped half way has changed some libraries.
    onError: () => client.invalidateQueries({ queryKey: ["admin", "faces"] }),
  });
}

export const useChooseFaceModel = () => useFaceModelChange<{ model: string }>("/api/admin/faces/model");
export const useCancelFaceModelDownload = () => useFaceModelChange<Record<string, never>>("/api/admin/faces/download/cancel");
export const useRemoveFaceModel = () => useFaceModelChange<{ model: string }>("/api/admin/faces/models/remove");

// ---- place names --------------------------------------------------------------

/** The administrator's view of place names; read again while a download runs, photos wait or are not counted yet, or names are removed. */
export function usePlaces({ enabled = true }: Options = {}) {
  return useQuery({
    queryKey: ["admin", "places"],
    enabled,
    queryFn: () => getJson("/api/admin/places", placesState),
    refetchInterval: (query) => {
      const state = query.state.data;
      if (state === undefined) return false;
      const parts = [state, state.landmarks];
      // Just turned on, nothing has counted the photos yet.
      const counting = parts.some((part) => part.on && part.waiting === undefined && part.damaged === undefined);
      if (counting || parts.some((part) => part.download !== undefined)) return 1000;
      return parts.some((part) => (part.waiting ?? 0) > 0 || part.removing) ? 3000 : false;
    },
  });
}

/** A change to place names; each answers the administrator's view again. `details` where the photos' details change too. */
function usePlacesChange(path: string, details: boolean) {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: () => sendJson("POST", path, {}, placesState),
    onSuccess: (answer) => {
      if (answer !== null) client.setQueryData(["admin", "places"], answer);
      if (details) return client.invalidateQueries({ queryKey: ["asset"] });
    },
    // A refused change may still have changed things: a file that could not be deleted leaves them off.
    onError: () => client.invalidateQueries({ queryKey: ["admin", "places"] }),
  });
}

export const useTurnOnPlaces = () => usePlacesChange("/api/admin/places/on", true);
export const useCancelPlaces = () => usePlacesChange("/api/admin/places/cancel", false);
export const useTurnOffPlaces = () => usePlacesChange("/api/admin/places/off", true);
export const useTurnOnLandmarks = () => usePlacesChange("/api/admin/places/landmarks/on", true);
export const useCancelLandmarks = () => usePlacesChange("/api/admin/places/landmarks/cancel", false);
export const useTurnOffLandmarks = () => usePlacesChange("/api/admin/places/landmarks/off", true);

export type MovingStart = { source: string; folder: string; library: string; apply: boolean };

export function useStartMoving() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: (body: MovingStart) => sendJson("POST", "/api/admin/migrate", body, null),
    onSettled: () => client.invalidateQueries({ queryKey: ["admin", "migrate"] }),
  });
}

export function useStopMoving() {
  const client = useQueryClient();
  return useMutation({
    gcTime: 0,
    mutationFn: () => sendJson("POST", "/api/admin/migrate/stop", {}, null),
    onSettled: () => client.invalidateQueries({ queryKey: ["admin", "migrate"] }),
  });
}

// ---- similar photos -----------------------------------------------------------

export type SimilarKind = "copies" | "shots";
export type LessCertain = "lined_up" | "same_second" | "kept_before" | "raw_pair" | "not_measured";

const similarPath = (slug: string) => `/api/v1/libraries/${enc(slug)}/similar`;

/** Whether what it says may be other in a moment. */
const isGoingOn = (state: SimilarState) => state.state === "looking" || state.state === "waiting";

/** How far a library is; with `poll` read again while photos are looked at or wait. */
export function useSimilarState(slug: string, { enabled = true, poll = false }: Options & { poll?: boolean } = {}) {
  return useQuery({
    queryKey: ["similar", slug, "state"],
    enabled,
    queryFn: () => getJson(`${similarPath(slug)}/state`, similarState),
    refetchInterval: ({ state: { data } }) => (poll && data !== undefined && isGoingOn(data) ? 3000 : false),
  });
}

/** Up to `limit` groups after the place `after`. */
export function readSimilarPage(slug: string, kind: SimilarKind, only: LessCertain | undefined, after: string | undefined, limit: number): Promise<SimilarPage> {
  const query = new URLSearchParams({ kind, limit: String(limit) });
  if (only !== undefined) query.set("only", only);
  if (after !== undefined) query.set("after", after);
  return getJson(`${similarPath(slug)}?${query.toString()}`, similarPage);
}

/** The groups there is something to decide about, 50 at a time, the newest import first. */
export function useSimilarGroups(slug: string, kind: SimilarKind, only?: LessCertain, { enabled = true }: Options = {}) {
  return useInfiniteQuery({
    queryKey: ["similar", slug, "groups", kind, only ?? ""],
    enabled,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) => readSimilarPage(slug, kind, only, pageParam, 50),
    getNextPageParam: (page) => page.next,
  });
}

/** One group settled. `decided` is the group's own: the server refuses one that was decided about since. */
export type KeepGroup = { op_id: string; keep: string[]; trash: string[]; merge: boolean; decided: number };

/** Settles 1 to 200 groups. Sent again with the same `op_id`s, it does nothing twice. */
export function keepSimilar(slug: string, groups: KeepGroup[]): Promise<SimilarAnswer> {
  return sendJson("POST", `${similarPath(slug)}/keep`, { groups }, similarAnswer) as Promise<SimilarAnswer>;
}

/** The groups of which every photo was kept, the newest decision first. */
export function useSimilarKept(slug: string, { enabled = true }: Options = {}) {
  return useInfiniteQuery({
    queryKey: ["similar", slug, "kept"],
    enabled,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam }) => {
      const after = pageParam === undefined ? "" : `&after=${enc(pageParam)}`;
      return getJson(`${similarPath(slug)}/kept?limit=50${after}`, similarKept);
    },
    getNextPageParam: (page) => page.next,
  });
}

/** Takes decisions back, so that their groups are asked about again. */
export function useClearKept(slug: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (what: { ids: string[] } | { all: true }) => sendJson("POST", `${similarPath(slug)}/kept/clear`, what, similarCleared) as Promise<{ cleared: number }>,
    onSettled: () => client.invalidateQueries({ queryKey: ["similar", slug] }),
  });
}

/** The administrator's view; with `follow` read again while a library is looked at or waits. */
export function useSimilarSettings({ enabled = true, follow = false }: Options & { follow?: boolean } = {}) {
  return useQuery({
    queryKey: ["admin", "similar"],
    enabled,
    queryFn: () => getJson("/api/admin/similar", similarSettings),
    refetchInterval: ({ state: { data } }) => (follow && data?.libraries.some((one) => isGoingOn(one.state)) === true ? 5000 : false),
  });
}

export function useSetSimilar() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (change: { on?: boolean; speed?: string; external?: boolean }) => sendJson("POST", "/api/admin/similar", change, similarSettings),
    onSuccess: (answer) => {
      if (answer !== null) client.setQueryData(["admin", "similar"], answer);
      return client.invalidateQueries({ queryKey: ["similar"] });
    },
  });
}
