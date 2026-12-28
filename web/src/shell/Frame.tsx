import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useRef, type ReactNode } from "react";
import { useReachable } from "../api/client";
import { useSession } from "../api/queries";
import { t } from "../i18n";
import { Button, ShowSidebar, useNoToolbar, useSidebar } from "../ui";
import { BatchResult, useEscapeClears } from "../organise/SelectionBar";
import { PhoneTabs } from "./PhoneTabs";
import { useAdministrator } from "./SettingsFrame";
import { Sidebar } from "./Sidebar";
import { OutcomeBar } from "./outside";
import { DropArea } from "../upload/DropArea";
import { UploadPanel } from "../upload/UploadPanel";

/**
 * The frame around every screen: the document scrolls; the sidebar (`nav`, its rows, and `foot`) stays at the left of the
 * window, and the page takes the room beside it. Hiding it slides it away while the page takes its new width at once, so
 * that the rows of photos are laid out once.
 */
export function Frame({ nav, foot, children }: { nav: ReactNode; foot?: ReactNode; children: ReactNode }) {
  const reachable = useReachable();
  const session = useSession().data;
  const lookOnly = session?.look_only === true;
  const administrator = useAdministrator();
  const client = useQueryClient();
  const { shown, room } = useSidebar();
  const bare = useNoToolbar();
  useEscapeClears();
  const content = useRef<HTMLDivElement>(null);
  return (
    <div className={shown ? "side:pl-59" : undefined}>
      <a
        href="#content"
        onClick={(event) => {
          event.preventDefault();
          content.current?.focus();
        }}
        className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-50 focus:rounded focus:bg-surface focus:px-4 focus:py-3 focus:text-ink"
      >
        {t("shell.skip")}
      </a>
      <Sidebar foot={foot}>{nav}</Sidebar>
      <BatchResult />
      {lookOnly ? <p className="bg-group px-4 py-2 break-words text-ink">{t("shell.lookOnly")}</p> : null}
      {session?.storage_away === true ? (
        <output className="block bg-warn px-4 py-2 break-words text-warn-ink">
          {t("shell.storageAway")}{" "}
          {administrator ? (
            <Link to="/settings/$section" params={{ section: "server" }} className="text-warn-ink underline">
              {t("shell.storageAwayWhy")}
            </Link>
          ) : null}
        </output>
      ) : null}
      <OutcomeBar />
      {reachable ? null : (
        <output className="sticky top-0 z-30 flex flex-wrap items-center gap-x-4 gap-y-2 bg-warn px-4 py-2 text-warn-ink">
          <span className="min-w-0 flex-1 break-words">
            <span className="block font-semibold">{t("common.unreachable")}</span>
            <span className="block">{t("shell.unreachableMore")}</span>
          </span>
          <Button onClick={() => void client.refetchQueries({ type: "active" })}>{t("common.tryAgain")}</Button>
        </output>
      )}
      {/* A page without a toolbar must not lose the way to the other pages. */}
      {bare && !shown ? (
        <div className="pointer-events-none sticky top-0 z-20 flex h-13 items-center px-2.5 *:pointer-events-auto max-rail:hidden rail:pl-4">
          <ShowSidebar room={room} />
        </div>
      ) : null}
      <div id="content" ref={content} tabIndex={-1} className="min-w-0 pb-[calc(3.5rem+env(safe-area-inset-bottom))] outline-none rail:pb-0">
        {children}
      </div>
      <PhoneTabs />
      <DropArea />
      <UploadPanel />
    </div>
  );
}
