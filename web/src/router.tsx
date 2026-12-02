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
import { useLibraries } from "./api/queries";
import type { Library } from "./api/shapes";
import { Account } from "./screens/Account";
import { Accounts } from "./screens/Accounts";
import { Backup } from "./screens/Backup";
import { Devices } from "./screens/Devices";
import { TimeZones } from "./screens/TimeZones";
import { Trash } from "./screens/Trash";
import { Timeline } from "./screens/Timeline";
import { parsePlace, type Place } from "./screens/timeline/place";
import { Viewer } from "./screens/Viewer";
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

const indexRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/",
  component: () => (
    <LibraryGate>{(library) => <Navigate to="/photos/$slug" params={{ slug: library.slug }} replace />}</LibraryGate>
  ),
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
    return <Viewer slug={slug} undated={false} assetId={assetId} />;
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
    return <Viewer slug={slug} undated assetId={assetId} />;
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

const sections = ["account", "devices", "time-zones", "accounts", "backup"];

const settingsRoute = createRoute({
  getParentRoute: () => rootRoute,
  path: "/settings/$section",
  validateSearch: (search: Record<string, unknown>): { library?: string } =>
    typeof search["library"] === "string" ? { library: search["library"] } : {},
  component: function SettingsPage() {
    const { section } = settingsRoute.useParams();
    if (!sections.includes(section)) return <NotFound />;
    return (
      <SettingsFrame>
        {section === "account" ? (
          <Account />
        ) : section === "devices" ? (
          <Devices />
        ) : section === "accounts" ? (
          <Accounts />
        ) : section === "backup" ? (
          <Backup />
        ) : (
          <LibraryGate>{(library) => <TimeZones slug={library.slug} />}</LibraryGate>
        )}
      </SettingsFrame>
    );
  },
});

const routeTree = rootRoute.addChildren([
  indexRoute,
  loginRoute,
  moreRoute,
  photosRoute.addChildren([photoRoute]),
  noDateRoute.addChildren([noDateAssetRoute]),
  trashRoute.addChildren([trashAssetRoute]),
  settingsRoute,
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
