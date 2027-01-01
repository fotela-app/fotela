import { Link } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { useClearKept, useSimilarKept } from "../api/queries";
import type { Library, SimilarKept } from "../api/shapes";
import { formatInstant, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { useWide } from "../shell/useWide";
import { BackIcon, Button, circle, Dialog, PageBar, Rows, word } from "../ui";
import { MARK, Sentence } from "./devices/AddPhone";

type Group = SimilarKept["kept"][number];

/** How many pictures of a group the row shows; the count says how many there are. */
const PICTURES = 5;

/** One kept group: its pictures, when it was kept and by whom, and the button that clears it. */
function KeptRow({ group, busy, error, onClear }: { group: Group; busy: boolean; error: unknown; onClear: (ids: string[]) => void }) {
  const inTrash = group.photos.filter((photo) => photo.trashed === true).length;
  return (
    <li className="flex min-w-0 flex-wrap items-center gap-3 px-3.5 py-2.5">
      <span className="flex min-w-0 gap-1 max-rail:w-full">
        {group.photos.slice(0, PICTURES).map((photo) => (
          <img
            key={photo.asset_id}
            loading="lazy"
            decoding="async"
            alt=""
            src={`/t/${photo.asset_id}/256?${photo.trashed === true ? "trash=1&" : ""}v=${photo.v}`}
            className={`h-11.5 w-15.5 min-w-0 rounded-[4px] bg-tile object-cover ${photo.trashed === true ? "opacity-40" : ""}`}
          />
        ))}
      </span>
      <div className="min-w-0 flex-1 basis-40">
        <p className="m-0">
          <span data-format>{t("similar.photos", { count: group.photos.length })}</span>
        </p>
        <div className="break-words text-xs text-muted">
          {group.by === undefined ? (
            <span data-format>{t("similar.keptOn", { when: formatInstant(group.at) })}</span>
          ) : (
            <Sentence text={t("similar.keptBy", { name: MARK, when: formatInstant(group.at) })}>
              <span translate="no">{group.by.name}</span>
            </Sentence>
          )}
        </div>
        {inTrash > 0 ? (
          <span data-format className="block break-words text-xs text-muted">
            {t("similar.inTrash", { count: inTrash })}
          </span>
        ) : null}
        <ErrorText error={error} />
      </div>
      <Button
        disabled={busy}
        aria-label={t("similar.clearNamed", { count: group.photos.length })}
        onClick={() => onClear(group.distinct_ids)}
        className="flex-none"
      >
        {t("similar.clear")}
      </Button>
    </li>
  );
}

/** The groups of which every photo was kept, with the way to be asked about them again. */
export function KeptGroups({ library }: { library: Library }) {
  const query = useSimilarKept(library.slug);
  const clear = useClearKept(library.slug);
  const { data, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = query;
  const [notice, setNotice] = useState("");
  const [asking, setAsking] = useState(false);
  const groups = useMemo(() => data?.pages.flatMap((page) => page.kept) ?? [], [data]);
  const total = data?.pages[0]?.total;
  const count = total === undefined ? undefined : t("similar.groups", { count: total });
  const wide = useWide();

  const sentinel = useRef<HTMLDivElement>(null);
  const loaded = groups.length;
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

  const heading = useRef<HTMLHeadingElement>(null);
  const clearing = (ids: string[]) => clear.variables !== undefined && "ids" in clear.variables && clear.variables.ids.join() === ids.join();
  // `clear.isPending` says so only once the page has drawn again: a press before that is caught here.
  const sending = useRef(false);
  const send = (what: { ids: string[] } | { all: true }) => {
    if (sending.current) return;
    sending.current = true;
    setNotice("");
    clear.mutate(what, {
      onSettled: () => {
        sending.current = false;
      },
      onSuccess: (answer) => {
        setAsking(false);
        setNotice(t("similar.cleared", { count: answer.cleared }));
      },
    });
  };
  const ask = () => {
    // A refusal of an earlier time is not this one's. A request under way is left to finish.
    if (!sending.current) clear.reset();
    setAsking(true);
  };
  // What had the focus may be gone: the row that was cleared, or the button that asked to clear all.
  // The list may be drawn again after the clearing is said, so both are watched.
  useEffect(() => {
    if (notice !== "" && document.activeElement === document.body) heading.current?.focus();
  }, [loaded, notice]);
  const clearingAll = clear.variables !== undefined && "all" in clear.variables;

  return (
    <main className="pb-8">
      <PageBar
        heading={{
          title: t("similar.keptGroups"),
          headingRef: heading,
          // On a phone the name has no room beside the button.
          subtitle: wide ? (
            <>
              <span translate="no">{library.name}</span>
              {count === undefined ? null : <span>{` · ${count}`}</span>}
            </>
          ) : (
            count
          ),
          back: (
            <Link to="/duplicates/$slug" params={{ slug: library.slug }} aria-label={t("similar.title")} title={t("similar.title")} className={circle}>
              <BackIcon size={18} />
            </Link>
          ),
          actions:
            total === undefined || total === 0 ? null : (
              <button type="button" onClick={ask} className={word}>
                {t("similar.clearAll")}
              </button>
            ),
        }}
      />
      <div className="mx-auto w-full max-w-180 min-w-0 px-3.5 pt-1 rail:px-6">
        <p className="mt-0 mb-3.5 break-words text-muted">{t("similar.keptLead")}</p>
        {data === undefined ? (
          query.isError ? (
            <div className="flex flex-col items-center gap-3 px-5 py-16 text-center">
              <ErrorText error={query.error} />
              <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <output className="block px-5 py-16 text-center text-muted">{t("common.loading")}</output>
          )
        ) : groups.length === 0 && !hasNextPage ? (
          <p className="m-0 px-5 py-16 text-center text-muted">{t("similar.keptNone")}</p>
        ) : (
          <Rows list>
            {groups.map((group) => (
              <KeptRow
                key={group.distinct_ids.join()}
                group={group}
                busy={clear.isPending && clearing(group.distinct_ids)}
                error={clear.isError && clearing(group.distinct_ids) ? clear.error : null}
                onClear={(ids) => send({ ids })}
              />
            ))}
          </Rows>
        )}
        {more ? <div ref={sentinel} aria-hidden="true" className="h-px" /> : null}
        {isFetchNextPageError ? (
          <div className="flex flex-col items-start gap-3 py-4">
            <ErrorText error={query.error} />
            <Button onClick={() => void fetchNextPage()}>{t("common.tryAgain")}</Button>
          </div>
        ) : null}
        <output className="block pt-2 text-muted">{notice}</output>
      </div>
      {asking && total !== undefined ? (
        <Dialog title={t("similar.clearAllTitle", { count: total })} onClose={() => setAsking(false)}>
          <div className="mt-3 flex flex-col gap-3">
            <p className="m-0 break-words text-muted">{t("similar.clearAllHint")}</p>
            {clearingAll ? <ErrorText error={clear.error} /> : null}
            <div className="flex flex-wrap justify-end gap-2">
              <Button onClick={() => setAsking(false)}>{t("common.cancel")}</Button>
              <Button variant="go" disabled={clear.isPending} onClick={() => send({ all: true })}>
                {t("similar.clearN", { count: total })}
              </Button>
            </div>
          </div>
        </Dialog>
      ) : null}
    </main>
  );
}
