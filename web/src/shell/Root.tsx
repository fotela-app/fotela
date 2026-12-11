import { Navigate, Outlet, useRouterState } from "@tanstack/react-router";
import { useEffect } from "react";
import { ApiError } from "../api/client";
import { useLoggedOut, useSession } from "../api/queries";
import { language, t } from "../i18n";
import { Login } from "../screens/Login";
import { BackupLine } from "./BackupLine";
import { Frame } from "./Frame";
import { useAdministrator } from "./SettingsFrame";
import { SideNav } from "./SideNav";
import { ErrorPage, LoadingPage, UnreachablePage } from "./states";

/** Decides what is shown: nothing, the login form, the first-run wizard, or the frame with the screen of the address. */
export function Root() {
  useLoggedOut();
  const session = useSession();
  const administrator = useAdministrator();
  const pathname = useRouterState({ select: (state) => state.location.pathname });
  const welcome = useRouterState({ select: (state) => state.location.pathname === "/" && state.location.search.welcome !== undefined });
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
  const { account, setup, no_login: noLogin } = session.data;
  // A server with no account and login on is set up first, whatever the address.
  if (setup && !noLogin && !welcome) return <Navigate to="/" search={{ welcome: "" }} replace />;
  // The address stays, so that after logging in the person is where they wanted to be.
  if (!account && !setup && !noLogin) return <Login />;
  if (pathname === "/login") return <Navigate to="/" replace />;
  // The wizard is a page of its own, for whoever may set the server up, and stays one element while the account it
  // makes changes who that is. Anyone else is sent to the start.
  if (welcome) return setup || administrator ? <Outlet /> : <Navigate to="/" replace />;
  return (
    <Frame
      nav={
        <>
          <SideNav />
          <BackupLine />
        </>
      }
    >
      <Outlet />
    </Frame>
  );
}
