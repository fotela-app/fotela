import { Navigate, Outlet, useRouterState } from "@tanstack/react-router";
import { useEffect } from "react";
import { ApiError } from "../api/client";
import { useLibraries, useLoggedOut, useMoving, useSession, useSimilarSettings, useWatch } from "../api/queries";
import { language, t } from "../i18n";
import { Login } from "../screens/Login";
import { AdminNav, AdminRow } from "./AdminNav";
import { Frame } from "./Frame";
import { photosLater } from "./later";
import { useAdministrator } from "./SettingsFrame";
import { AccountRow } from "./Sidebar";
import { SideNav } from "./SideNav";
import { uploadsFor } from "../upload/uploads";
import { ErrorPage, LoadingPage, UnreachablePage } from "./states";

/** Decides what is shown: nothing, the login form, the first-run wizard, or the frame with the screen of the address. */
export function Root() {
  useLoggedOut();
  const session = useSession();
  const administrator = useAdministrator();
  // Only a server with no account, login on and no photos yet is sent to the wizard; the libraries say which.
  const unclaimed = session.data?.setup === true && !session.data.no_login;
  const pathname = useRouterState({ select: (state) => state.location.pathname });
  // An administrator at the start page of a server without a photo is led to bringing photos in. Only "/", where a
  // login ends: an address somebody opened on purpose is left alone. The route that is drawn says so, not the
  // address, which changes first: the start page must not be drawn, and go on to the photos, while the wizard loads.
  const startPage = useRouterState({ select: (state) => state.matches.at(-1)?.routeId === "/" });
  const atStart = startPage && session.data?.account?.role === "administrator" && !session.data.no_login && !photosLater();
  const libraries = useLibraries({ enabled: unclaimed || atStart });
  const noPhotos = libraries.data?.every((one) => one.dated + one.undated + one.trashed === 0) ?? false;
  // One of them has to take photos in, as an external one does not. With none at all, `NoLibrary` leads to the wizard.
  const bare = atStart && noPhotos && libraries.data?.some((one) => one.uploads) === true && !libraries.isError;
  // Photos that are on their way, from a watched folder or another service, are not asked for.
  const watch = useWatch({ enabled: bare });
  const moving = useMoving({ enabled: bare });
  // Whether somebody answered the question about duplicates, which the wizard asks before photos are brought in.
  const similar = useSimilarSettings({ enabled: bare });
  const welcome = pathname === "/welcome";
  // Files being sent wait while nobody is logged in, and are the same person's only.
  const here = session.data === undefined ? undefined : (session.data.account?.account_id ?? (session.data.setup || session.data.no_login ? "" : null));
  useEffect(() => {
    if (here !== undefined) uploadsFor(here);
  }, [here]);
  useEffect(() => {
    document.documentElement.lang = language;
    document.title = t("common.product");
  }, []);

  // A session read before stays when reading it again fails: the photos already loaded can be looked at.
  if (!session.data) {
    if (!session.isError) return <LoadingPage />;
    const retry = () => void session.refetch();
    const error = session.error;
    return error instanceof ApiError && error.kind === "network" ? (
      <UnreachablePage onRetry={retry} />
    ) : (
      <ErrorPage error={error} onRetry={retry} />
    );
  }
  // Joining and resetting a password are for someone with no session: no frame, no navigation, no login form.
  if (pathname === "/join" || pathname === "/reset") return <Outlet />;
  const { account, setup, no_login: noLogin } = session.data;
  // A new server, with no account, login on and no photos, is set up first, whatever the address. One that already
  // has photos shows them as before, with the sidebar's offer to set up accounts.
  if (unclaimed && !welcome) {
    if (libraries.isPending) return <LoadingPage />;
    if (noPhotos) return <Navigate to="/welcome" replace />;
  }
  // Waited for, because the start page goes on to the photos by itself. A read that fails leaves it to do so.
  if (atStart) {
    if (libraries.isPending || (bare && (watch.isPending || moving.isPending || similar.isPending))) return <LoadingPage />;
    if (bare && !watch.isError && !moving.isError && watch.data?.folders.length === 0 && moving.data?.running === undefined) {
      // A read that fails counts as answered.
      return <Navigate to="/welcome" search={{ step: similar.data?.asked === false ? "duplicates" : "photos" }} replace />;
    }
  }
  // The address stays, so that after logging in the person is where they wanted to be.
  if (!account && !setup && !noLogin) return <Login service={session.data.sign_in?.name} />;
  if (pathname === "/login") return <Navigate to="/" replace />;
  // The wizard is a page of its own, for whoever may set the server up, and stays one element while the account it
  // makes changes who that is. Anyone else is sent to the start.
  if (welcome) return setup || administrator ? <Outlet /> : <Navigate to="/" replace />;
  return (
    <Frame
      // Administration has a sidebar of its own, for those it is for; a person's own settings keep the photos'.
      nav={administrator && (pathname === "/admin" || pathname.startsWith("/admin/")) ? <AdminNav /> : <SideNav />}
      foot={
        <>
          <AdminRow />
          <AccountRow />
        </>
      }
    >
      <Outlet />
    </Frame>
  );
}
