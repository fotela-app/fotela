import {
  createRootRoute,
  createRoute,
  createRouter,
  Navigate,
  useRouter,
  type ErrorComponentProps,
  type RouterHistory,
} from "@tanstack/react-router";
import type { ReactNode } from "react";
import { type LessCertain, useLibraries, useShared } from "./api/queries";
import type { Library } from "./api/shapes";
import { Account } from "./screens/Account";
import { Family } from "./screens/family/Family";
import { FamilyPerson } from "./screens/family/Person";
import { Join } from "./screens/join/Join";
import { Reset } from "./screens/join/Reset";
import { Backup } from "./screens/Backup";
import { Address } from "./screens/console/Address";
import { Duplicates as DuplicatesSettings } from "./screens/console/Duplicates";
import { Imports } from "./screens/console/Imports";
import { LastImport } from "./screens/console/LastImport";
import { Libraries } from "./screens/console/Libraries";
import { LibraryPage } from "./screens/console/Library";
import { Maintenance } from "./screens/console/Maintenance";
import { Overview } from "./screens/console/Overview";
import { FaceModels } from "./screens/console/FaceModels";
import { Places } from "./screens/console/Places";
import { Search } from "./screens/console/Search";
import { System } from "./screens/console/System";
import { Album } from "./screens/Album";
import { Albums } from "./screens/Albums";
import { People } from "./screens/People";
import { Person, personSearch } from "./screens/Person";
import { Review } from "./screens/Review";
import { Shared } from "./screens/Shared";
import { SharedAlbum } from "./screens/SharedAlbum";
import { Duplicates } from "./screens/Duplicates";
import { KeptGroups } from "./screens/KeptGroups";
import { Favourites } from "./screens/Favourites";
import { Tag, tagSearch } from "./screens/Tag";
import { Tags } from "./screens/Tags";
import { TimeZones } from "./screens/TimeZones";
import { Trash } from "./screens/Trash";
import { Timeline } from "./screens/Timeline";
import { parsePlace, type Place } from "./screens/timeline/place";
import { Viewer } from "./screens/Viewer";
import { welcomeSearch } from "./screens/welcome/steps";
import { Welcome } from "./screens/welcome/Welcome";
import { More } from "./shell/More";
import { Root } from "./shell/Root";
import { SettingsFrame } from "./shell/SettingsFrame";
import { ErrorPage, LoadingPage, NoLibrary, NotFound } from "./shell/states";
import { useCurrentLibrary } from "./shell/useCurrentLibrary";

/** Waits for the libraries, then gives the screen the one of `slug`, or the current one when there is no slug. */
function LibraryGate({ slug, children }: { slug?: string; children: (library: Library) => ReactNode }) {
  const libraries = useLibraries();
  const current = useCurrentLibrary();
  // What was read before stays when reading it again fails: the bar of the frame says so.
  if (!libraries.data) {
    return libraries.isError ? <ErrorPage error={libraries.error} onRetry={() => void libraries.refetch()} /> : <LoadingPage />;
  }
  if (libraries.data.length === 0) return <NoLibrary />;
  const library = slug === undefined ? current : libraries.data.find((one) => one.slug === slug);
  return library ? children(library) : <NotFound />;
}

const rootRoute = createRootRoute({ component: Root });

/** A library to start in; with none, the albums shown to the account if there are any, else the way to make a library. */
function StartPage() {
  const libraries = useLibraries();
  const shared = useShared({ enabled: libraries.data?.length === 0 });
  if (libraries.data?.length === 0) {
    if (shared.data === undefined && !shared.isError) return <LoadingPage />;
    if (shared.data !== undefined && shared.data.albums.length > 0) return <Navigate to="/shared" replace />;
  }
  return <LibraryGate>{(library) => <Navigate to="/photos/$slug" params={{ slug: library.slug }} replace />}</LibraryGate>;
}

const indexRoute = createRoute({ getParentRoute: () => rootRoute, path: "/", component: StartPage });

// The first-run wizard. Root lets only those who may set the server up see it.
const welcomeRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/welcome",
  validateSearch: welcomeSearch,
  component: function WelcomePage() {
    const { step, of, way } = welcomeRoute.useSearch();
    return <Welcome asked={step} of={of} way={way} />;
  },
});

// Root shows the form and sends the person on; the route has nothing of its own.
const loginRoute = createRoute({ getParentRoute: () => rootRoute, path: "/login", component: () => null });

const moreRoute = createRoute({ getParentRoute: () => rootRoute, path: "/more", component: More });

const photosRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/photos/$slug",
  // The place in the timeline: the month and the first photo in view.
  validateSearch: (search: Record<string, unknown>): Place => parsePlace(search),
  component: function PhotosPage() {
    const { slug } = photosRoute.useParams();
    return <LibraryGate slug={slug}>{() => <Timeline slug={slug} undated={false} />}</LibraryGate>;
  },
});
const photoRoute = createRoute({
  getParentRoute: () => photosRoute,
  path: "$assetId",
  component: function PhotoPage() {
    const { slug, assetId } = photoRoute.useParams();
    return <Viewer slug={slug} source={{ kind: "dated" }} assetId={assetId} />;
  },
});

const noDateRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/no-date/$slug",
  component: function NoDatePage() {
    const { slug } = noDateRoute.useParams();
    return <LibraryGate slug={slug}>{() => <Timeline slug={slug} undated />}</LibraryGate>;
  },
});
const noDateAssetRoute = createRoute({
  getParentRoute: () => noDateRoute,
  path: "$assetId",
  component: function NoDateAssetPage() {
    const { slug, assetId } = noDateAssetRoute.useParams();
    return <Viewer slug={slug} source={{ kind: "undated" }} assetId={assetId} />;
  },
});

const favouritesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/favorites/$slug",
  component: function FavouritesPage() {
    const { slug } = favouritesRoute.useParams();
    return <LibraryGate slug={slug}>{(library) => <Favourites slug={slug} writer={library.level !== "reader"} />}</LibraryGate>;
  },
});
const favouriteRoute = createRoute({
  getParentRoute: () => favouritesRoute,
  path: "$assetId",
  component: function FavouritePage() {
    const { slug, assetId } = favouriteRoute.useParams();
    const back = { to: "/favorites/$slug", params: { slug } };
    return <Viewer slug={slug} source={{ kind: "collection", filter: { favorite: true }, back }} assetId={assetId} />;
  },
});

const albumsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/albums/$slug",
  component: function AlbumsPage() {
    const { slug } = albumsRoute.useParams();
    return <LibraryGate slug={slug}>{(library) => <Albums slug={slug} writer={library.level !== "reader"} />}</LibraryGate>;
  },
});
const albumRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/albums/$slug/$albumId",
  component: function AlbumPage() {
    const { slug, albumId } = albumRoute.useParams();
    return <LibraryGate slug={slug}>{(library) => <Album slug={slug} albumId={albumId} writer={library.level !== "reader"} />}</LibraryGate>;
  },
});
const albumAssetRoute = createRoute({
  getParentRoute: () => albumRoute,
  path: "$assetId",
  component: function AlbumAssetPage() {
    const { slug, albumId, assetId } = albumAssetRoute.useParams();
    const back = { to: "/albums/$slug/$albumId", params: { slug, albumId } };
    return <Viewer slug={slug} source={{ kind: "collection", filter: { album: albumId }, back }} assetId={assetId} />;
  },
});

const peopleRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/people/$slug",
  component: function PeoplePage() {
    const { slug } = peopleRoute.useParams();
    return <LibraryGate slug={slug}>{(library) => <People slug={slug} writer={library.level !== "reader"} />}</LibraryGate>;
  },
});
const personRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/people/$slug/$personId",
  validateSearch: personSearch,
  component: function PersonPage() {
    const { slug, personId } = personRoute.useParams();
    const { order } = personRoute.useSearch();
    return <LibraryGate slug={slug}>{(library) => <Person slug={slug} personId={personId} writer={library.level !== "reader"} order={order} />}</LibraryGate>;
  },
});
const personAssetRoute = createRoute({
  getParentRoute: () => personRoute,
  path: "$assetId",
  component: function PersonAssetPage() {
    const { slug, personId, assetId } = personAssetRoute.useParams();
    const { order } = personAssetRoute.useSearch();
    const back = { to: "/people/$slug/$personId", params: { slug, personId }, ...(order === undefined ? {} : { search: { order } }) };
    return <Viewer slug={slug} source={{ kind: "collection", filter: { person: personId, order }, back }} assetId={assetId} />;
  },
});
// The questions about faces: an address that shares no place with a person's, whichever router reads it.
const reviewRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/faces/$slug",
  component: function ReviewPage() {
    const { slug } = reviewRoute.useParams();
    return <LibraryGate slug={slug}>{(library) => <Review slug={slug} writer={library.level !== "reader"} />}</LibraryGate>;
  },
});

// Addressed by album id alone: an account shown an album may hold no grant on its library.
const sharedRoute = createRoute({ getParentRoute: () => rootRoute, path: "/shared", component: Shared });
const sharedAlbumRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/shared/$albumId",
  component: function SharedAlbumPage() {
    const { albumId } = sharedAlbumRoute.useParams();
    return <SharedAlbum albumId={albumId} />;
  },
});
const sharedAssetRoute = createRoute({
  getParentRoute: () => sharedAlbumRoute,
  path: "$assetId",
  component: function SharedAssetPage() {
    const { albumId, assetId } = sharedAssetRoute.useParams();
    const back = { to: "/shared/$albumId", params: { albumId } };
    return <Viewer slug="" source={{ kind: "collection", filter: { shared: albumId }, back }} assetId={assetId} />;
  },
});

const familyRoute = createRoute({ getParentRoute: () => rootRoute, path: "/family", component: Family });
const familyPersonRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/family/$accountId",
  component: function FamilyPersonPage() {
    const { accountId } = familyPersonRoute.useParams();
    return <FamilyPerson accountId={accountId} />;
  },
});

// For someone with no session: Root shows them with no frame.
const joinRoute = createRoute({ getParentRoute: () => rootRoute, path: "/join", component: Join });
const resetRoute = createRoute({ getParentRoute: () => rootRoute, path: "/reset", component: Reset });

const tagsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/tags/$slug",
  component: function TagsPage() {
    const { slug } = tagsRoute.useParams();
    return <LibraryGate slug={slug}>{() => <Tags slug={slug} />}</LibraryGate>;
  },
});

const tagRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/tag/$slug",
  // The tag is the search parameter; without one there is no such page.
  validateSearch: tagSearch,
  component: function TagPage() {
    const { slug } = tagRoute.useParams();
    const { name } = tagRoute.useSearch();
    if (name === "") return <NotFound />;
    return <LibraryGate slug={slug}>{(library) => <Tag slug={slug} name={name} writer={library.level !== "reader"} />}</LibraryGate>;
  },
});
const tagAssetRoute = createRoute({
  getParentRoute: () => tagRoute,
  path: "$assetId",
  component: function TagAssetPage() {
    const { slug, assetId } = tagAssetRoute.useParams();
    const { name } = tagAssetRoute.useSearch();
    const back = { to: "/tag/$slug", params: { slug }, search: { name } };
    return <Viewer slug={slug} source={{ kind: "collection", filter: { tag: name }, back }} assetId={assetId} />;
  },
});

const LESS_CERTAIN: readonly LessCertain[] = ["lined_up", "same_second", "kept_before", "raw_pair"];

/** `?list=shots`: the similar shots; `?only=`: the copies of one kind. */
// Both keys are always answered: the router keeps what the address said of a key that is left out.
function duplicatesSearch(search: Record<string, unknown>): { list?: "shots" | undefined; only?: LessCertain | undefined } {
  const list = search["list"] === "shots" ? "shots" : undefined;
  const only = list === undefined ? LESS_CERTAIN.find((one) => one === search["only"]) : undefined;
  return { list, only };
}

// Who may only look at a library decides nothing in it, and the server answers them none of this.
const duplicatesRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/duplicates/$slug",
  validateSearch: duplicatesSearch,
  component: function DuplicatesPage() {
    const { slug } = duplicatesRoute.useParams();
    const { list, only } = duplicatesRoute.useSearch();
    return (
      <LibraryGate slug={slug}>
        {(library) => (library.level === "reader" ? <NotFound /> : <Duplicates library={library} kind={list ?? "copies"} only={only} />)}
      </LibraryGate>
    );
  },
});
const keptGroupsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/duplicates/$slug/kept",
  component: function KeptGroupsPage() {
    const { slug } = keptGroupsRoute.useParams();
    return <LibraryGate slug={slug}>{(library) => (library.level === "reader" ? <NotFound /> : <KeptGroups library={library} />)}</LibraryGate>;
  },
});

const trashRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/trash/$slug",
  component: function TrashPage() {
    const { slug } = trashRoute.useParams();
    return <LibraryGate slug={slug}>{(library) => <Trash slug={slug} writer={library.level !== "reader"} />}</LibraryGate>;
  },
});
const trashAssetRoute = createRoute({
  getParentRoute: () => trashRoute,
  path: "$assetId",
  // The screen above shows the dialog, from the address.
  component: () => null,
});

/** `?library=`: the library the photos show, which a page of the settings keeps. */
const librarySearch = (search: Record<string, unknown>): { library?: string } =>
  typeof search["library"] === "string" ? { library: search["library"] } : {};

/** The sections of `/settings` that are now under `/admin`, by their old names: the old addresses still lead there. */
const movedToAdmin: Record<string, string> = {
  server: "address",
  "watched-folders": "imports",
  "from-another-service": "imports",
  libraries: "libraries",
  search: "search",
  backup: "backup",
  maintenance: "maintenance",
};

const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings/$section",
  validateSearch: librarySearch,
  component: function SettingsPage() {
    const { section } = settingsRoute.useParams();
    const search = settingsRoute.useSearch();
    if (section === "accounts") return <Navigate to="/family" replace />;
    if (section === "devices") return <Navigate to="/settings/$section" params={{ section: "account" }} search={search} replace />;
    const moved = Object.hasOwn(movedToAdmin, section) ? movedToAdmin[section] : undefined;
    if (moved !== undefined) return <Navigate to="/admin/$section" params={{ section: moved }} search={search} replace />;
    if (section !== "account" && section !== "time-zones") return <NotFound />;
    return (
      <SettingsFrame back={section === "account" ? "more" : "account"}>
        {section === "account" ? <Account /> : <LibraryGate>{(library) => <TimeZones slug={library.slug} />}</LibraryGate>}
      </SettingsFrame>
    );
  },
});

const adminRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/admin",
  validateSearch: librarySearch,
  component: () => (
    <SettingsFrame back="more">
      <Overview />
    </SettingsFrame>
  ),
});

const adminSections = new Map([
  ["libraries", Libraries],
  ["imports", Imports],
  ["search", Search],
  ["faces", FaceModels],
  ["duplicates", DuplicatesSettings],
  ["places", Places],
  ["backup", Backup],
  ["maintenance", Maintenance],
  ["address", Address],
  ["system", System],
]);

const adminSectionRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/admin/$section",
  validateSearch: librarySearch,
  component: function AdminPage() {
    const { section } = adminSectionRoute.useParams();
    const Page = adminSections.get(section);
    if (Page === undefined) return <NotFound />;
    return (
      <SettingsFrame back="overview">
        <Page />
      </SettingsFrame>
    );
  },
});

// `library`, not `slug`: `useCurrentLibrary` takes a `slug` for the library being looked at, which an administrator's page does not change.
const adminLibraryRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/admin/libraries/$library",
  validateSearch: librarySearch,
  component: () => (
    <SettingsFrame back="overview">
      <LibraryPage />
    </SettingsFrame>
  ),
});

const lastImportRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/admin/imports/last",
  validateSearch: librarySearch,
  component: () => (
    <SettingsFrame back="overview">
      <LastImport />
    </SettingsFrame>
  ),
});

const routeTree = rootRoute.addChildren([
  indexRoute,
  welcomeRoute,
  loginRoute,
  moreRoute,
  photosRoute.addChildren([photoRoute]),
  favouritesRoute.addChildren([favouriteRoute]),
  albumsRoute,
  albumRoute.addChildren([albumAssetRoute]),
  peopleRoute,
  personRoute.addChildren([personAssetRoute]),
  reviewRoute,
  sharedRoute,
  sharedAlbumRoute.addChildren([sharedAssetRoute]),
  familyRoute,
  familyPersonRoute,
  joinRoute,
  resetRoute,
  tagsRoute,
  tagRoute.addChildren([tagAssetRoute]),
  noDateRoute.addChildren([noDateAssetRoute]),
  duplicatesRoute,
  keptGroupsRoute,
  trashRoute.addChildren([trashAssetRoute]),
  settingsRoute,
  adminRoute,
  adminSectionRoute,
  adminLibraryRoute,
  lastImportRoute,
]);

function RouteError({ error, reset }: ErrorComponentProps) {
  const router = useRouter();
  return (
    <ErrorPage
      error={error}
      onRetry={() => {
        reset();
        void router.invalidate();
      }}
    />
  );
}

export function createAppRouter(history?: RouterHistory) {
  return createRouter({
    routeTree,
    ...(history ? { history } : {}),
    defaultErrorComponent: RouteError,
    defaultNotFoundComponent: NotFound,
    // The timeline keeps its own place (in the address); the router would put back an old position over it.
    scrollRestoration: ({ location }) => !location.pathname.startsWith("/photos/"),
    defaultPreload: false,
  });
}

declare module "@tanstack/react-router" {
  interface Register {
    router: ReturnType<typeof createAppRouter>;
  }
}
