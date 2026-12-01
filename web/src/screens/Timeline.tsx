import { Outlet, useRouter, useRouterState } from "@tanstack/react-router";
import { useEffect, useMemo, useRef } from "react";
import { useTimeline } from "../api/queries";
import { formatMonth, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button } from "../ui";
import { groupByMonth } from "./timeline/groups";
import { useKeepPlace } from "./timeline/keepPlace";
import { Tile } from "./timeline/Tile";

const grid =
  "grid grid-cols-[repeat(auto-fill,minmax(92px,1fr))] rail:grid-cols-[repeat(auto-fill,minmax(132px,1fr))] gap-[3px]";
const SKELETON = Array.from({ length: 24 }, (_, index) => index);

/** The id of the asset the viewer is open on, if it is open. */
function useOpenAsset(): string | undefined {
  return useRouterState({
    select: (state) => {
      const params = state.matches.at(-1)?.params as Record<string, unknown> | undefined;
      const id = params?.["assetId"];
      return typeof id === "string" ? id : undefined;
    },
  });
}

export function Timeline({ slug, undated }: { slug: string; undated: boolean }) {
  const query = useTimeline(slug, undated);
  const { data, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = query;
  const items = useMemo(() => data?.pages.flatMap((page) => page.items) ?? [], [data]);
  const ids = useMemo(() => items.map((item) => item.id), [items]);
  const groups = useMemo(() => groupByMonth(items, undated), [items, undated]);
  useKeepPlace(ids);

  const root = useRef<HTMLDivElement>(null);
  const sentinel = useRef<HTMLDivElement>(null);
  const loaded = items.length;

  // The element after the last group, watched afresh after every page: when it
  // is still in reach, the observer says so at once and the next page is asked for.
  const more = data !== undefined && hasNextPage && !isFetchNextPageError;
  useEffect(() => {
    const element = sentinel.current;
    if (!more || isFetching || !element) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) void fetchNextPage();
      },
      { rootMargin: "1200px" },
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, [more, isFetching, loaded, fetchNextPage]);

  // Changing library or timeline starts at the top.
  const shown = useRef(`${slug}/${undated}`);
  useEffect(() => {
    const now = `${slug}/${undated}`;
    if (shown.current === now) return;
    shown.current = now;
    window.scrollTo(0, 0);
  }, [slug, undated]);

  // Coming back from the viewer: the tile of the photo that was open.
  const router = useRouter();
  const open = useOpenAsset();
  const last = useRef<string | undefined>(undefined);
  useEffect(() => {
    if (open !== undefined) {
      last.current = open;
      return;
    }
    const id = last.current;
    last.current = undefined;
    if (id === undefined) return;
    const bring = () => {
      const tile = Array.from(root.current?.querySelectorAll<HTMLElement>("[data-asset]") ?? []).find(
        (one) => one.dataset["asset"] === id,
      );
      tile?.scrollIntoView({ block: "nearest" });
      tile?.focus({ preventScroll: true });
    };
    bring();
    // Going back, the router then puts the page where it was when the viewer was opened; the photo
    // last shown may be far from there.
    const here = router.state.location.pathname;
    const off = router.subscribe("onRendered", (event) => {
      off();
      if (event.toLocation.pathname === here) bring();
    });
    return off;
  }, [open, router]);

  const status =
    data === undefined
      ? ""
      : loaded === 0
        ? undated
          ? t("timeline.emptyUndated")
          : t("timeline.empty")
        : hasNextPage
          ? ""
          : t("timeline.shown", { count: loaded });

  return (
    <main>
      <h1 className="sr-only">{undated ? t("shell.noDate") : t("shell.photos")}</h1>
      <div ref={root} inert={open !== undefined}>
        {data === undefined ? (
          query.isError ? (
            <div className="flex flex-col items-start gap-4 p-4">
              <ErrorText error={query.error} />
              <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <div aria-busy="true" className={`${grid} px-1`}>
              <span className="sr-only">{t("common.loading")}</span>
              {SKELETON.map((index) => (
                <div key={index} className="aspect-square animate-pulse bg-tile" />
              ))}
            </div>
          )
        ) : (
          groups.map((group) => (
            <section key={group.key}>
              {undated ? null : (
                <h2 className="sticky top-16 z-10 bg-bg px-4 py-2">
                  {group.month === null ? (
                    t("timeline.unknownMonth")
                  ) : (
                    <time dateTime={group.month}>
                      {formatMonth(group.items[0]?.captured ?? "") ?? t("timeline.unknownMonth")}
                    </time>
                  )}
                </h2>
              )}
              <div className={`${grid} px-1`}>
                {group.items.map((item) => (
                  <Tile key={item.id} item={item} slug={slug} undated={undated} />
                ))}
              </div>
            </section>
          ))
        )}
        {more ? <div ref={sentinel} aria-hidden="true" className="h-px" /> : null}
        {isFetchNextPageError ? (
          <div className="flex flex-col items-start gap-4 p-4">
            <ErrorText error={query.error} />
            <Button onClick={() => void fetchNextPage()}>{t("common.tryAgain")}</Button>
          </div>
        ) : null}
        <output className="block p-4 text-muted">
          {status}
        </output>
      </div>
      <Outlet />
    </main>
  );
}
