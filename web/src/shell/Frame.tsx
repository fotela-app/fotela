import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useRef, type ReactNode } from "react";
import { useReachable } from "../api/client";
import { useSession } from "../api/queries";
import { t } from "../i18n";
import { Button } from "../ui";
import { BatchResult, SelectionBar, useEscapeClears } from "../organise/SelectionBar";
import { useSelectionCount } from "../organise/selection";
import { PhoneTabs } from "./PhoneTabs";
import { useAdministrator } from "./SettingsFrame";
import { TopBar } from "./TopBar";
import { useWide } from "./useWide";
import { OutcomeBar } from "./outside";
import { DropArea } from "../upload/DropArea";
import { UploadPanel } from "../upload/UploadPanel";

/**
 * The frame around every screen: the document scrolls, the bar and the sidebar (`nav`, a column) stay. While anything
 * is selected, on a phone the selection's bar takes the top bar's place; on a wider screen the toolbar above the photos
 * holds the selection (`SelectionTools`).
 */
export function Frame({ nav, children }: { nav: ReactNode; children: ReactNode }) {
  const reachable = useReachable();
  const session = useSession().data;
  const lookOnly = session?.look_only === true;
  const administrator = useAdministrator();
  const client = useQueryClient();
  const selected = useSelectionCount() > 0;
  const wide = useWide();
  useEscapeClears();
  const content = useRef<HTMLDivElement>(null);
  return (
    <div className="flex min-h-dvh flex-col">
      <a
        href="#content"
        onClick={(event) => {
          event.preventDefault();
          content.current?.focus();
        }}
        className="sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-40 focus:rounded focus:bg-surface focus:px-4 focus:py-3 focus:text-ink"
      >
        {t("shell.skip")}
      </a>
      {selected && !wide ? <SelectionBar /> : <TopBar />}
      <BatchResult />
      {lookOnly ? <p className="bg-hover px-4 py-2 break-words text-ink">{t("shell.lookOnly")}</p> : null}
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
        <output className="sticky top-14 z-30 flex flex-wrap items-center gap-x-4 gap-y-2 bg-warn px-4 py-2 text-warn-ink">
          <span className="min-w-0 flex-1 break-words">
            <span className="block font-semibold">{t("common.unreachable")}</span>
            <span className="block">{t("shell.unreachableMore")}</span>
          </span>
          <Button onClick={() => void client.refetchQueries({ type: "active" })}>{t("common.tryAgain")}</Button>
        </output>
      )}
      <div className="flex flex-1 items-start">
        <aside className="sticky top-14 hidden h-[calc(100dvh-3.5rem)] w-18 flex-none flex-col overflow-y-auto bg-surface px-2 py-3 rail:flex wide:w-62 wide:px-3 wide:pt-3.5 wide:pb-3">
          {nav}
        </aside>
        <div
          id="content"
          ref={content}
          tabIndex={-1}
          className="min-w-0 flex-1 pb-[calc(3.5rem+env(safe-area-inset-bottom))] outline-none rail:pb-0"
        >
          {children}
        </div>
      </div>
      <PhoneTabs />
      <DropArea />
      <UploadPanel />
    </div>
  );
}
