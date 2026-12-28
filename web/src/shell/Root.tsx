import { Navigate, Outlet, useRouterState } from "@tanstack/react-router";
import { useEffect } from "react";
import { ApiError } from "../api/client";
import { useLibraries, useLoggedOut, useSession } from "../api/queries";
import { language, t } from "../i18n";
import { Login } from "../screens/Login";
import { BackupLine } from "./BackupLine";
import { Frame } from "./Frame";
import { SettingsNav, useAdministrator } from "./SettingsFrame";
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
  const libraries = useLibraries({ enabled: unclaimed });
  const pathname = useRouterState({ select: (state) => state.location.pathname });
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
    const empty = libraries.data?.every((one) => one.dated + one.undated + one.trashed === 0) ?? false;
    if (empty) return <Navigate to="/welcome" replace />;
  }
  // The address stays, so that after logging in the person is where they wanted to be.
  if (!account && !setup && !noLogin) return <Login service={session.data.sign_in?.name} />;
  if (pathname === "/login") return <Navigate to="/" replace />;
  // The wizard is a page of its own, for whoever may set the server up, and stays one element while the account it
  // makes changes who that is. Anyone else is sent to the start.
  if (welcome) return setup || administrator ? <Outlet /> : <Navigate to="/" replace />;
  return (
    <Frame
      // The settings have a sidebar of their own, with the way back to the photos.
      nav={pathname.startsWith("/settings/") || pathname === "/admin" || pathname.startsWith("/admin/") ? <SettingsNav /> : <SideNav />}
      foot={
        <>
          <BackupLine />
          <AccountRow />
        </>
      }
    >
      <Outlet />
    </Frame>
  );
}
