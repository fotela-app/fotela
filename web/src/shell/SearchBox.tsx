// The search field of a library's toolbar, and its results in a panel under it (not a page of their own).
import { Link } from "@tanstack/react-router";
import { useQueryClient } from "@tanstack/react-query";
import { type FormEvent, useCallback, useEffect, useId, useRef, useState } from "react";
import { ApiError } from "../api/client";
import { type SearchFilters, useFacesOn, useLibraries, usePersons, useSearch, useSearchState } from "../api/queries";
import type { Item } from "../api/shapes";
import { formatMoment, t } from "../i18n";
import { typeLabel } from "../screens/timeline/groups";
import { Button, capsule, circle, CloseIcon, inputClass, SearchIcon } from "../ui";
import { ErrorText } from "./ErrorText";
import { useAdministrator } from "./SettingsFrame";
import { useWide } from "./useWide";

/** The longest search a server takes that does not say (`max_characters`). */
const MAX_CHARACTERS = 1000;

/** How long the words rest before they are searched for; Enter searches at once. */
const PAUSE_MS = 500;

/** A photo found: its thumbnail, opening it in the viewer of the library's photos. */
function Found({ slug, item, onOpen }: { slug: string; item: Item; onOpen: () => void }) {
  // Named and drawn as the timeline's tile: its kind and when it was taken, a thumbnail only when there is one.
  const [failed, setFailed] = useState<string | null>(null);
  const type = typeLabel(item) ?? t("timeline.video");
  const when = (item.captured === undefined ? null : formatMoment(item.captured)) ?? item.name ?? "";
  const label = when === "" ? type : t("timeline.tile", { type, when });
  const inside =
    item.thumb && failed !== item.version ? (
      <img
        src={`/t/${encodeURIComponent(item.id)}/256?v=${encodeURIComponent(item.version)}`}
        alt=""
        loading="lazy"
        onError={() => setFailed(item.version)}
        className="size-full object-cover"
      />
    ) : (
      <span className="flex size-full flex-col items-center justify-center gap-1 p-1 text-center text-xs text-muted">
        <b className="max-w-full break-words">{type}</b>
        <span className="max-w-full break-words">{t("timeline.noPreview")}</span>
      </span>
    );
  const look = "block aspect-square overflow-hidden rounded bg-hover focus-visible:outline-2 focus-visible:outline-accent";
  return item.captured === undefined ? (
    <Link to="/no-date/$slug/$assetId" params={{ slug, assetId: item.id }} aria-label={label} className={look} onClick={onOpen}>
      {inside}
    </Link>
  ) : (
    <Link to="/photos/$slug/$assetId" params={{ slug, assetId: item.id }} aria-label={label} className={look} onClick={onOpen}>
      {inside}
    </Link>
  );
}

/** What a search keeps to besides its words. */
function Filters({ slug, filters, onChange }: { slug: string; filters: SearchFilters; onChange: (filters: SearchFilters) => void }) {
  const id = useId();
  const facesOn = useFacesOn(slug);
  const people = usePersons(slug, { enabled: facesOn }).data ?? [];
  const day = (value: string) => (value === "" ? undefined : value);
  const set = (change: Partial<SearchFilters>) => {
    const next: SearchFilters = { ...filters, ...change };
    for (const key of Object.keys(next) as (keyof SearchFilters)[]) if (next[key] === undefined || next[key] === false) delete next[key];
    onChange(next);
  };
  return (
    <details className="min-w-0">
      <summary className="flex min-h-11 cursor-pointer items-center text-accent">{t("search.filters")}</summary>
      <div className="flex min-w-0 flex-wrap items-end gap-3 pb-2">
        <label className="flex min-w-0 flex-col gap-1 text-sm" htmlFor={`${id}-from`}>
          {t("search.from")}
          <input id={`${id}-from`} type="date" className={inputClass} value={filters.from ?? ""} onChange={(event) => set({ from: day(event.target.value) })} />
        </label>
        <label className="flex min-w-0 flex-col gap-1 text-sm" htmlFor={`${id}-to`}>
          {t("search.to")}
          <input id={`${id}-to`} type="date" className={inputClass} value={filters.to ?? ""} onChange={(event) => set({ to: day(event.target.value) })} />
        </label>
        {people.length > 0 ? (
          <label className="flex min-w-0 flex-col gap-1 text-sm" htmlFor={`${id}-person`}>
            {t("search.person")}
            <select id={`${id}-person`} className={inputClass} value={filters.person ?? ""} onChange={(event) => set({ person: day(event.target.value) })}>
              <option value="">{t("search.anyone")}</option>
              {people.map((person) => (
                <option key={person.person_id} value={person.person_id} translate="no">
                  {person.name}
                </option>
              ))}
            </select>
          </label>
        ) : null}
        <label className="flex min-h-11 items-center gap-2">
          <input
            type="checkbox"
            className="size-5 flex-none"
            checked={filters.favorite === true}
            onChange={(event) => set({ favorite: event.target.checked })}
          />
          <span>{t("search.favourites")}</span>
        </label>
      </div>
    </details>
  );
}

/** The results of the words asked, or why there are none. */
function Results({ slug, words, filters, onOpen }: { slug: string; words: string; filters: SearchFilters; onOpen: () => void }) {
  const client = useQueryClient();
  const state = useSearchState(slug);
  const administrator = useAdministrator();
  const backwards = filters.from !== undefined && filters.to !== undefined && filters.from > filters.to;
  // The search whose less likely matches were asked for: another search shows its likely ones again.
  const searchKey = JSON.stringify([slug, words, filters]);
  const [shownAll, setShownAll] = useState<string | null>(null);
  const found = useSearch(slug, words, filters, {
    enabled: state.data?.ready === true && !backwards,
  });
  const error = found.error;
  // A search ranked under a model search has since moved from is asked again from its start.
  useEffect(() => {
    if (error instanceof ApiError && error.status === 410) void client.resetQueries({ queryKey: ["search", slug, "results"] });
  }, [error, client, slug]);
  if (backwards) return <p className="text-danger">{t("search.dateOrder")}</p>;
  const standing = state.data;
  if (standing !== undefined && !standing.ready) {
    return (
      <div className="flex flex-col gap-1">
        {standing.reason === undefined ? (
          <p>{t("search.off")}</p>
        ) : (
          <p>
            {t("search.offWhy")}{" "}
            <span lang="en" translate="no">
              {standing.reason}
            </span>
          </p>
        )}
        {administrator ? <p className="text-sm text-muted">{t("search.offAdministrator")}</p> : null}
      </div>
    );
  }
  if (words.trim() === "") return <p className="text-sm text-muted">{t("search.hint")}</p>;
  if (error !== null && !(error instanceof ApiError && error.status === 410)) {
    return (
      <div className="flex flex-col gap-1">
        <p>{t("search.failed")}</p>
        <ErrorText error={error} />
      </div>
    );
  }
  const pages = found.data?.pages ?? [];
  if (pages.length === 0) return <p aria-live="polite">{t("search.searching")}</p>;
  const items = pages.flatMap((page) => page.items);
  const first = pages[0];
  const waiting = first?.waiting ?? 0;
  // The likely matches come first; the rest only once asked for. A server older than `likely` counts every photo.
  const likely = first?.likely ?? Number.POSITIVE_INFINITY;
  const everything = shownAll === searchKey;
  const shown = everything ? items : items.slice(0, likely);
  const best = shown.slice(0, likely);
  const rest = shown.slice(likely);
  const moreLikely = !everything && items.length < likely && found.hasNextPage;
  const lessLikely = !everything && !moreLikely && (items.length > likely || found.hasNextPage);
  const tiles = (list: typeof items) => (
    <ul className="grid grid-cols-[repeat(auto-fill,minmax(5.5rem,1fr))] gap-1">
      {list.map((item) => (
        <li key={item.id}>
          <Found slug={slug} item={item} onOpen={onOpen} />
        </li>
      ))}
    </ul>
  );
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <p className="text-sm text-muted" aria-live="polite" data-format>
        {shown.length > 0 ? t("search.results", { count: shown.length }) : lessLikely ? t("search.noneLikely") : t("search.none")}
      </p>
      {waiting > 0 ? (
        <p className="text-sm text-muted" data-format>
          {t("search.waiting", { count: waiting })}
        </p>
      ) : null}
      {best.length > 0 ? tiles(best) : null}
      {rest.length > 0 ? (
        <>
          <h3 className="mt-2 text-sm font-semibold">{t("search.lessLikely")}</h3>
          {tiles(rest)}
        </>
      ) : null}
      {lessLikely ? (
        <div>
          <Button
            disabled={found.isFetchingNextPage}
            onClick={() => {
              setShownAll(searchKey);
              if (items.length <= likely && found.hasNextPage) void found.fetchNextPage();
            }}
          >
            {t("search.showLessLikely")}
          </Button>
        </div>
      ) : (everything || moreLikely) && found.hasNextPage ? (
        <div>
          <Button disabled={found.isFetchingNextPage} onClick={() => void found.fetchNextPage()}>
            {t("search.showMore")}
          </Button>
        </div>
      ) : null}
    </div>
  );
}

/**
 * The search field of a library's toolbar, its results in a panel under it. On a phone it is a button that opens the
 * field across the toolbar. `/` puts the cursor in it; Escape closes the panel.
 */
export function SearchBox({ slug, onShown }: { slug: string; onShown?: (shown: boolean) => void }) {
  const wide = useWide();
  const library = useLibraries().data?.find((one) => one.slug === slug)?.name ?? slug;
  const panelId = useId();
  const field = useRef<HTMLInputElement>(null);
  const box = useRef<HTMLDivElement>(null);
  const [typed, setTyped] = useState("");
  const [words, setWords] = useState("");
  const [filters, setFilters] = useState<SearchFilters>({});
  const [open, setOpen] = useState(false);
  // Asked with the first key, as the results ask it too: a page where nobody searches asks nothing.
  const most = useSearchState(slug, { enabled: open }).data?.max_characters ?? MAX_CHARACTERS;
  // On a phone the field is shown only once asked for.
  const [shown, setShown] = useState(false);

  useEffect(() => {
    const timer = window.setTimeout(() => setWords(typed), PAUSE_MS);
    return () => window.clearTimeout(timer);
  }, [typed]);

  useEffect(() => {
    const key = (event: KeyboardEvent) => {
      const target = event.target as HTMLElement | null;
      const typing = target !== null && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
      if (event.key === "/" && !typing && !event.metaKey && !event.ctrlKey && !event.altKey) {
        event.preventDefault();
        setShown(true);
        window.requestAnimationFrame(() => field.current?.focus());
      }
    };
    document.addEventListener("keydown", key);
    return () => document.removeEventListener("keydown", key);
  }, []);

  // On a phone the open field takes the toolbar's row: what else is there makes way.
  useEffect(() => {
    onShown?.(!wide && shown);
    return () => onShown?.(false);
  }, [wide, shown, onShown]);

  const close = useCallback(() => {
    setOpen(false);
    if (!wide) setShown(false);
  }, [wide]);

  // Closed by a press outside it, or by Escape inside it (on a phone, the field too).
  useEffect(() => {
    if (!open && (wide || !shown)) return;
    const away = (event: PointerEvent) => {
      if (box.current !== null && !box.current.contains(event.target as Node)) close();
    };
    const escape = (event: KeyboardEvent) => {
      if (event.key === "Escape" && box.current !== null && box.current.contains(event.target as Node)) {
        event.stopPropagation();
        close();
      }
    };
    document.addEventListener("pointerdown", away);
    document.addEventListener("keydown", escape);
    return () => {
      document.removeEventListener("pointerdown", away);
      document.removeEventListener("keydown", escape);
    };
  }, [open, shown, wide, close]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    setWords(typed);
    setOpen(true);
  };

  if (!wide && !shown) {
    return (
      <button
        type="button"
        aria-label={t("search.open")}
        title={t("search.open")}
        className={circle}
        onClick={() => {
          setShown(true);
          window.requestAnimationFrame(() => field.current?.focus());
        }}
      >
        <SearchIcon />
      </button>
    );
  }

  return (
    <div ref={box} className={wide ? "w-37.5 flex-none @min-[860px]:w-47.5" : "absolute inset-x-2.5 top-1/2 z-30 -translate-y-1/2"}>
      <search>
        <form onSubmit={submit} className="flex items-center gap-2">
          <label className={`${capsule} w-full min-w-0 shrink gap-1.5 px-2.5 text-muted has-focus-visible:outline-2 has-focus-visible:outline-accent`}>
            <SearchIcon size={15} />
            <input
              ref={field}
              type="search"
              enterKeyHint="search"
              aria-label={t("search.fieldIn", { library })}
              aria-controls={panelId}
              placeholder={t("search.field")}
              value={typed}
              // Counted by the browser in UTF-16 units, so never more characters than the server takes; an emoji counts as two.
              maxLength={most}
              onChange={(event) => {
                setTyped(event.target.value);
                // The panel is opened by what is typed, not by the cursor coming in: Tab goes on past the field.
                setOpen(event.target.value.trim() !== "");
              }}
              onFocus={() => setOpen(typed.trim() !== "")}
              className="-my-px h-11 min-w-0 flex-1 rail:pointer-fine:my-0 rail:pointer-fine:h-7.5 border-0 bg-transparent p-0 text-ink outline-none placeholder:text-muted placeholder:opacity-100 max-rail:text-input"
            />
          </label>
          {!wide ? (
            <button type="button" aria-label={t("search.close")} title={t("search.close")} onClick={close} className={circle}>
              <CloseIcon />
            </button>
          ) : null}
        </form>
      </search>
      {open ? (
        <div
          id={panelId}
          data-search-panel
          // Under the toolbar, which it is placed by, and never wider than it; on a phone as wide as the field across the bar.
          className={`absolute top-full z-30 flex max-h-[70vh] flex-col gap-2 overflow-y-auto rounded-xl bg-surface p-3 shadow-panel ${
            wide ? "right-3 w-[min(36rem,calc(100%-1.5rem))]" : "inset-x-0 mt-2"
          }`}
        >
          <Filters slug={slug} filters={filters} onChange={setFilters} />
          <Results slug={slug} words={words} filters={filters} onOpen={close} />
        </div>
      ) : null}
    </div>
  );
}
