import { Link, useRouter, useRouterState } from "@tanstack/react-router";
import { useEffect, useMemo, useRef, useState } from "react";
import { useRestore, useTrash } from "../api/queries";
import type { TrashPage } from "../api/shapes";
import { formatInstant, formatMoment, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Dialog, PageBar } from "../ui";
import { typeLabel } from "./timeline/groups";

type Entry = TrashPage["items"][number];

const grid = "m-0 grid list-none grid-cols-[repeat(auto-fill,minmax(132px,1fr))] gap-1 px-2 py-0";

/** The id of the asset the dialog is open on, if it is open. */
function useOpenAsset(): string | undefined {
  return useRouterState({
    select: (state) => {
      const params = state.matches.at(-1)?.params as Record<string, unknown> | undefined;
      const id = params?.["assetId"];
      return typeof id === "string" ? id : undefined;
    },
  });
}

const nameOf = (item: Entry) => item.name ?? typeLabel(item) ?? t("timeline.video");

function When({ label, iso, size = "text-sm" }: { label: string; iso: string; size?: string }) {
  return (
    <span className={`block break-words text-muted ${size}`}>
      {label} <time dateTime={iso}>{formatInstant(iso)}</time>
    </span>
  );
}

/** One thing in the trash: its picture, until when it is kept, and for a writer a Restore button. */
function TrashTile({ item, slug, writer, onRestore, error }: { item: Entry; slug: string; writer: boolean; onRestore: (id: string) => void; error: unknown }) {
  const [failed, setFailed] = useState<string | null>(null);
  const name = nameOf(item);
  return (
    <li className="flex min-w-0 flex-col gap-1">
      <Link
        to="/trash/$slug/$assetId"
        params={{ slug, assetId: item.id }}
        resetScroll={false}
        data-asset={item.id}
        aria-label={t("trash.tile", { type: typeLabel(item) ?? t("timeline.video"), name })}
        className="relative block aspect-square overflow-hidden rounded-[2px] bg-tile"
      >
        {item.thumb && failed !== item.version ? (
          <img
            loading="lazy"
            decoding="async"
            alt=""
            src={`/t/${item.id}/256?trash=1&v=${item.version}`}
            onError={() => setFailed(item.version)}
            className="absolute inset-0 size-full object-cover"
          />
        ) : (
          <span className="absolute inset-0 flex min-w-0 flex-col items-center justify-center gap-1 p-1 text-center text-xs text-muted">
            <b translate={typeLabel(item) === null ? undefined : "no"} className="max-w-full break-words">
              {typeLabel(item) ?? t("timeline.video")}
            </b>
            <span className="max-w-full break-words">{t("timeline.noPreview")}</span>
          </span>
        )}
      </Link>
      <When label={t("trash.keptUntil")} iso={item.kept_until} size="text-xs" />
      {writer ? (
        <Button variant="plain" aria-label={t("trash.restoreNamed", { name })} onClick={() => onRestore(item.id)}>
          {t("trash.restore")}
        </Button>
      ) : null}
      {error ? <ErrorText error={error} /> : null}
    </li>
  );
}

function Details({ item, writer, slug, onRestore, error }: { item: Entry; writer: boolean; slug: string; onRestore: (id: string) => void; error: unknown }) {
  const router = useRouter();
  const [failed, setFailed] = useState<string | null>(null);
  const name = nameOf(item);
  const close = () => void router.navigate({ to: "/trash/$slug", params: { slug }, replace: true, resetScroll: false });
  return (
    <Dialog title={t("trash.title")} onClose={close}>
      <div className="mt-3 flex flex-col gap-3">
        {item.thumb && failed !== item.version ? (
          <img
            alt={item.name ?? ""}
            translate={item.name === undefined ? undefined : "no"}
            src={`/t/${item.id}/1440?trash=1&v=${item.version}`}
            onError={() => setFailed(item.version)}
            className="max-h-[60dvh] max-w-full object-contain"
          />
        ) : (
          <b translate={typeLabel(item) === null ? undefined : "no"} className="break-words">
            {typeLabel(item) ?? t("timeline.video")}
          </b>
        )}
        <strong translate={item.name === undefined && typeLabel(item) === null ? undefined : "no"} className="break-words">
          {name}
        </strong>
        {item.captured !== undefined && formatMoment(item.captured) !== null ? (
          <span className="text-sm text-muted">
            <time dateTime={item.captured}>{formatMoment(item.captured)}</time>
          </span>
        ) : null}
        <When label={t("trash.movedOn")} iso={item.trashed_at} />
        <When label={t("trash.keptUntil")} iso={item.kept_until} />
        {error ? <ErrorText error={error} /> : null}
        <div className="flex flex-wrap gap-3">
          {writer ? (
            <Button variant="go" onClick={() => onRestore(item.id)}>
              {t("trash.restore")}
            </Button>
          ) : null}
          <Button variant="plain" onClick={close}>
            {t("common.close")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}

export function Trash({ slug, writer }: { slug: string; writer: boolean }) {
  const query = useTrash(slug);
  const restore = useRestore(slug);
  const router = useRouter();
  const { data, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = query;
  const [notice, setNotice] = useState("");
  const items = useMemo(() => data?.pages.flatMap((page) => page.items) ?? [], [data]);
  const open = useOpenAsset();
  const opened = open === undefined ? undefined : items.find((item) => item.id === open);

  const sentinel = useRef<HTMLDivElement>(null);
  const loaded = items.length;
  const more = data !== undefined && hasNextPage && !isFetchNextPageError;
  const seeking = open !== undefined && opened === undefined;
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
  // An address that names a photo further down: read on until it is there.
  useEffect(() => {
    if (seeking && more && !isFetching) void fetchNextPage();
  }, [seeking, more, isFetching, loaded, fetchNextPage]);

  // `restore.isPending` says so only once the page has drawn again: a press before that is caught here.
  const restoring = useRef(false);
  const press = (id: string) => {
    if (restoring.current || restore.isPending) return;
    restoring.current = true;
    setNotice("");
    restore.mutate(id, {
      onSettled: () => {
        restoring.current = false;
      },
      onSuccess: () => {
        setNotice(t("trash.restored"));
        if (open === id) void router.navigate({ to: "/trash/$slug", params: { slug }, replace: true, resetScroll: false });
      },
    });
  };
  // What had the focus may be gone: the button of a tile that was restored, or a
  // dialog that was opened by its address, with nothing to give the focus back to.
  const heading = useRef<HTMLHeadingElement>(null);
  const before = useRef(open);
  useEffect(() => {
    const closed = before.current;
    before.current = open;
    if (open !== undefined || document.activeElement !== document.body) return;
    if (closed === undefined && notice === "") return;
    const tile = closed === undefined ? null : document.querySelector<HTMLElement>(`[data-asset="${CSS.escape(closed)}"]`);
    (tile ?? heading.current)?.focus();
  }, [open, loaded, notice]);

  const failedId = restore.isError ? restore.variables : undefined;

  return (
    <main className="pb-8">
      <PageBar heading={{ title: t("trash.title"), headingRef: heading }} />
      <p className="mx-5 mt-1 mb-3.5 max-w-[68ch] break-words text-muted">{t("trash.intro")}</p>
      <div>
        {data === undefined ? (
          query.isError ? (
            <div className="flex flex-col items-center gap-3 px-5 py-16 text-center">
              <ErrorText error={query.error} />
              <Button onClick={() => void query.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <output className="block px-5 py-16 text-center text-muted">{t("common.loading")}</output>
          )
        ) : items.length === 0 && !hasNextPage ? (
          <p className="m-0 px-5 py-16 text-center text-muted">{t("trash.empty")}</p>
        ) : (
          <ul className={grid}>
            {items.map((item) => (
              <TrashTile
                key={item.id}
                item={item}
                slug={slug}
                writer={writer}
                onRestore={press}
                error={failedId === item.id ? restore.error : null}
              />
            ))}
          </ul>
        )}
        {more ? <div ref={sentinel} aria-hidden="true" className="h-px" /> : null}
        {isFetchNextPageError ? (
          <div className="flex flex-col items-start gap-3 px-5 py-4">
            <ErrorText error={query.error} />
            <Button onClick={() => void fetchNextPage()}>{t("common.tryAgain")}</Button>
          </div>
        ) : null}
        <output className="block px-5 pt-2 text-muted">{notice}</output>
      </div>
      {seeking && !hasNextPage && data !== undefined ? <p className="m-0 px-5 text-muted">{t("trash.notFound")}</p> : null}
      {opened ? (
        <Details
          item={opened}
          slug={slug}
          writer={writer}
          onRestore={press}
          error={failedId === opened.id ? restore.error : null}
        />
      ) : null}
    </main>
  );
}
