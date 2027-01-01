import { useQuery } from "@tanstack/react-query";
import { Link, useRouter } from "@tanstack/react-router";
import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { useSimilarGroups, useSimilarState, type LessCertain, type SimilarKind } from "../api/queries";
import type { Library, SimilarGroup, SimilarPage, SimilarState } from "../api/shapes";
import { formatBytes, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { LibraryPill } from "../shell/LibraryPicker";
import { useAdministrator } from "../shell/SettingsFrame";
import { useWide } from "../shell/useWide";
import { keyOf, pickBy, type Pick } from "../similar/choice";
import { GroupCard } from "../similar/GroupCard";
import { ManyBar } from "../similar/ManyBar";
import { Questions } from "../similar/Questions";
import { readGroups, useManyRun } from "../similar/run";
import { RunResult } from "../similar/RunResult";
import { StateLine } from "../similar/StateLine";
import { Button, capsule, CheckIcon, EllipsisIcon, PageBar, Segmented, tool, UpDownIcon } from "../ui";
import { Menu, menuEntry } from "./viewer/Menu";

const KINDS = [
  ["lined_up", "similar.linedUp"],
  ["same_second", "similar.sameSecond"],
  ["kept_before", "similar.keptBefore"],
  ["raw_pair", "similar.rawPair"],
] as const;

const body = "flex min-w-0 flex-col px-3.5 pt-1.5 pb-8 rail:px-5";

/** The groups of copies or of similar shots in a library, to decide about. */
export function Duplicates({ library, kind, only }: { library: Library; kind: SimilarKind; only: LessCertain | undefined }) {
  // What is kept in the page belongs to one library.
  return <Page key={library.slug} slug={library.slug} kind={kind} only={only} />;
}

function Failed({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  return (
    <div className="flex flex-col items-center gap-3 px-5 py-16 text-center">
      <ErrorText error={error} />
      <Button onClick={onRetry}>{t("common.tryAgain")}</Button>
    </div>
  );
}

const loading = <output className="block px-5 py-16 text-center text-muted">{t("common.loading")}</output>;

function Page({ slug, kind, only }: { slug: string; kind: SimilarKind; only: LessCertain | undefined }) {
  const state = useSimilarState(slug, { poll: true });
  const off = state.data?.state === "off";
  if (state.data !== undefined && !off) return <List slug={slug} kind={kind} only={only} state={state.data} />;
  return (
    <main>
      <PageBar heading={{ title: t("similar.title") }}>
        <LibraryPill slug={slug} />
      </PageBar>
      {state.data !== undefined ? <Off state={state.data} /> : state.isError ? <Failed error={state.error} onRetry={() => void state.refetch()} /> : loading}
    </main>
  );
}

/** While nothing is looked at: the questions, or who can turn it on. */
function Off({ state }: { state: SimilarState }) {
  const administrator = useAdministrator();
  if (state.external_left_out === true) {
    return (
      <div className={body}>
        <StateLine state={state} />
        <p className="m-0 text-muted">{t("similar.leftOutHint")}</p>
      </div>
    );
  }
  if (administrator) return <Questions where="page" />;
  return (
    <div className="flex flex-col items-center gap-1 px-5 py-16 text-center">
      <h2 className="m-0 text-md font-bold">{t("similar.offTitle")}</h2>
      <p className="m-0 text-muted">{t("similar.offHint")}</p>
    </div>
  );
}

/** The menu that narrows the list of copies to one of the kinds that are less certain. */
function Narrow({ only, numbers, onChange }: { only: LessCertain | undefined; numbers: SimilarPage["less_certain"] | undefined; onChange: (only: LessCertain | undefined) => void }) {
  const what = t(KINDS.find(([kind]) => kind === only)?.[1] ?? "similar.allGroups");
  const kinds = KINDS.filter(([kind]) => (numbers?.[kind] ?? 0) > 0);
  if (only === undefined && kinds.length === 0) return null;
  const items = [
    { kind: undefined as LessCertain | undefined, label: t("similar.allGroups") },
    ...kinds.map(([kind, label]) => ({ kind: kind as LessCertain | undefined, label: t("similar.kindCount", { kind: t(label), count: numbers![kind] }) })),
  ];
  return (
    <div className={capsule}>
      <Menu
        label={t("similar.show", { what })}
        className={tool}
        icon={
          <>
            <span className="max-w-40 truncate">{what}</span>
            <UpDownIcon size={12} />
          </>
        }
      >
        {(close) =>
          items.map((item) => (
            <button
              key={item.kind ?? "all"}
              type="button"
              role="menuitemcheckbox"
              aria-checked={item.kind === only}
              data-format
              className={menuEntry}
              onClick={() => {
                close();
                onChange(item.kind);
              }}
            >
              <span className="inline-flex size-4 flex-none">{item.kind === only ? <CheckIcon size={14} /> : null}</span>
              {item.label}
            </button>
          ))
        }
      </Menu>
    </div>
  );
}

/** The groups of every page read, each once. */
function distinct(groups: readonly SimilarGroup[]): SimilarGroup[] {
  return [...new Map(groups.map((group) => [group.id, group])).values()];
}

const NONE: ReadonlySet<string> = new Set();

/** How often a list that lacks groups found since is read again, while more of them may come. */
const READ_AGAIN_MS = 4000;

function List({ slug, kind, only, state }: { slug: string; kind: SimilarKind; only: LessCertain | undefined; state: SimilarState }) {
  const query = useSimilarGroups(slug, kind, only);
  const { data, hasNextPage, isFetching, isFetchNextPageError, fetchNextPage } = query;
  const router = useRouter();
  const wide = useWide();
  const administrator = useAdministrator();
  const { run, start } = useManyRun();
  const busy = run?.phase === "running" || run?.phase === "undoing";

  const [hand, setHand] = useState<ReadonlyMap<string, Pick>>(new Map());
  const [merge, setMerge] = useState(true);
  // The groups just settled, which the list may still hold.
  const [gone, setGone] = useState<ReadonlySet<string>>(NONE);
  const list = `${kind} ${only ?? ""}`;
  const [ticks, setTicks] = useState({ list, keys: NONE });
  /** "Show them": the photos of the groups that had changed. */
  const [show, setShow] = useState<{ list: string; kind: SimilarKind; assets: readonly string[] } | null>(null);
  // Another list takes the ticks away, and shows all of itself.
  if (ticks.list !== list) {
    setTicks({ list, keys: NONE });
    setShow(null);
  }

  // A narrowed list gives numbers of its own, so those of the whole list are remembered.
  const first = data?.pages[0];
  const [numbers, setNumbers] = useState<SimilarPage["less_certain"]>();
  if (kind === "copies" && only === undefined && first !== undefined && numbers !== first.less_certain) setNumbers(first.less_certain);
  // Opened narrowed, only the number of that kind is known.
  const offered = numbers ?? (first === undefined || only === undefined ? undefined : { lined_up: 0, same_second: 0, kept_before: 0, raw_pair: 0, [only]: first.less_certain[only] });

  const [seen, setSeen] = useState(run);
  if (run !== seen) {
    setSeen(run);
    if (run !== null && run.slug === slug) {
      // What was taken back or could not be sent is listed again; the server says what is left of it.
      if (run.phase === "undone" || run.error !== undefined) setGone(NONE);
      else if (run.changed.length > 0) {
        const refused = new Set(run.changed.map((assets) => [...assets].sort().join(" ")));
        if ([...gone].some((key) => refused.has(key))) setGone(new Set([...gone].filter((key) => !refused.has(key))));
      }
    }
  }

  const showKind = show?.kind ?? kind;
  const changed = useQuery({ queryKey: ["similar", slug, "show", showKind], enabled: show !== null, queryFn: () => readGroups(slug, showKind) });

  // Groups found while the list is open come after those already there, so that nothing moves under a person's hands.
  const [order, setOrder] = useState<{ list: string; ids: ReadonlyMap<string, number> }>({ list, ids: new Map() });
  const loaded = useMemo(() => distinct(data?.pages.flatMap((page) => page.groups) ?? []), [data]);
  const placed = order.list === list ? order.ids : new Map<string, number>();
  const fresh = loaded.filter((group) => !placed.has(group.id));
  if (fresh.length > 0) setOrder({ list, ids: new Map([...placed, ...fresh.map((group, i) => [group.id, placed.size + i] as const)]) });
  const inOrder = useMemo(() => [...loaded].sort((a, b) => (order.ids.get(a.id) ?? 0) - (order.ids.get(b.id) ?? 0)), [loaded, order]);
  const all = show === null ? inOrder : (changed.data ?? []).filter((group) => group.photos.some((photo) => show.assets.includes(photo.asset_id)));
  const groups = all.filter((group) => !gone.has(keyOf(group)));
  const ticked = groups.filter((group) => ticks.keys.has(keyOf(group)));

  // More were found than the list knows of. Of a narrowed list only the first ones can be told.
  const found = state.found?.[kind] ?? 0;
  const { refetch } = query;
  const behind = first !== undefined && !busy && found > (only === undefined ? first.total : 0) && (only === undefined || first.total === 0);
  const nowFound = useRef(found);
  const readFor = useRef<number>(undefined);
  useEffect(() => {
    nowFound.current = found;
  }, [found]);
  useEffect(() => {
    if (!behind) return;
    // Once for each number found: the list may rightly hold fewer.
    const readAgain = () => {
      if (readFor.current === nowFound.current) return;
      readFor.current = nowFound.current;
      void refetch();
    };
    readAgain();
    const timer = setInterval(readAgain, READ_AGAIN_MS);
    return () => clearInterval(timer);
  }, [behind, state.state, refetch]);

  const main = useRef<HTMLElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  // Where the focus goes once a settled group is off the page: a group's key, or null for the page's heading.
  const focus = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    const key = focus.current;
    if (key === undefined) return;
    focus.current = undefined;
    const section = [...(main.current?.querySelectorAll<HTMLElement>("[data-group]") ?? [])].find((one) => one.dataset["group"] === key);
    (section?.querySelector("h2") ?? heading.current)?.focus();
  }, [gone]);

  const sentinel = useRef<HTMLDivElement>(null);
  const more = show === null && data !== undefined && hasNextPage && !isFetchNextPageError;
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
  }, [more, isFetching, loaded.length, fetchNextPage]);

  const settle = (group: SimilarGroup, pick: Pick) => {
    const key = keyOf(group);
    const next = groups[groups.findIndex((one) => keyOf(one) === key) + 1];
    focus.current = next === undefined ? null : keyOf(next);
    setGone((was) => new Set(was).add(key));
    void start({ slug, kind: group.kind === "shots" ? "shots" : "copies", ...(pick.rule === undefined ? {} : { rule: pick.rule }), takes: [{ group, pick }], merge });
  };

  const goTo = (next: SimilarKind, narrowed: LessCertain | undefined) =>
    void router.navigate({ to: "/duplicates/$slug", params: { slug }, search: { list: next === "shots" ? "shots" : undefined, only: narrowed }, replace: true });

  const segments = (
    <Segmented
      label={t("similar.list")}
      value={kind}
      options={[
        { value: "copies", label: t("similar.title") },
        { value: "shots", label: t("similar.shotsTitle") },
      ]}
      onChange={(next) => goTo(next, undefined)}
    />
  );
  const narrow = kind === "copies" ? <Narrow only={only} numbers={offered} onChange={(narrowed) => goTo(kind, narrowed)} /> : null;

  const subtitle = (): ReactNode => {
    if (first === undefined) return undefined;
    if (first.total === 0) return t("similar.nothingToDecide");
    const count = t("similar.groups", { count: first.total });
    const bytes = state.found?.bytes ?? 0;
    return kind === "copies" && only === undefined && !first.external && bytes > 0 ? t("similar.canBeFreed", { groups: count, size: formatBytes(bytes) }) : count;
  };

  const card = (group: SimilarGroup) => {
    const key = keyOf(group);
    return (
      <GroupCard
        key={key}
        slug={slug}
        group={group}
        pick={hand.get(key) ?? pickBy(group, group.kind === "shots" ? "best" : "recommended")!}
        external={first?.external === true}
        ticked={ticks.keys.has(key)}
        merge={merge}
        busy={busy}
        onTick={() => {
          const keys = new Set(ticks.keys);
          if (!keys.delete(key)) keys.add(key);
          setTicks({ list, keys });
        }}
        onPick={(pick) => setHand((was) => new Map(was).set(key, pick))}
        onMerge={setMerge}
        onSettle={(pick) => settle(group, pick)}
      />
    );
  };

  const groupsShown = (): ReactNode => {
    if (show !== null) {
      if (changed.data === undefined) return changed.isError ? <Failed error={changed.error} onRetry={() => void changed.refetch()} /> : loading;
      return (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2 py-2">
            <p className="m-0">{t(groups.length === 0 ? "similar.nothingLeft" : "similar.onlyChanged")}</p>
            <Button onClick={() => setShow(null)}>{t("similar.showAll")}</Button>
          </div>
          {groups.map(card)}
        </>
      );
    }
    if (data === undefined) return query.isError ? <Failed error={query.error} onRetry={() => void query.refetch()} /> : loading;
    if (groups.length > 0 || hasNextPage) return <div>{groups.map(card)}</div>;
    return (
      <div className="flex flex-col items-center gap-2 px-5 py-16 text-center">
        <span className="flex text-good">
          <CheckIcon size={40} />
        </span>
        <h2 className="m-0 text-md font-bold">{t(kind === "shots" ? "similar.emptyShots" : "similar.empty")}</h2>
        <p className="m-0 text-muted">{t(state.state === "done" ? "similar.emptyHint" : "similar.emptyYet")}</p>
        {state.kept > 0 ? (
          <Link to="/duplicates/$slug/kept" params={{ slug }} data-format className="inline-flex min-h-11 items-center font-medium text-accent rail:pointer-fine:min-h-7">
            {t("similar.showKept", { count: state.kept })}
          </Link>
        ) : null}
        {/* On a phone the menu is in the bar of many, which is not there: a narrowed list must still have a way out. */}
        {!wide && only !== undefined ? narrow : null}
      </div>
    );
  };

  return (
    <main ref={main} className="min-w-0">
      <PageBar heading={{ title: t(kind === "shots" ? "similar.shotsTitle" : "similar.title"), subtitle: subtitle(), headingRef: heading }}>
        {wide ? narrow : null}
        {wide ? <div className="glass flex flex-none rounded-full">{segments}</div> : null}
        <LibraryPill slug={slug} />
        <div className={capsule}>
          <Menu label={t("similar.more")} className={tool} icon={<EllipsisIcon size={18} />}>
            {(close) => (
              <>
                <Link to="/duplicates/$slug/kept" params={{ slug }} role="menuitem" className={menuEntry} onClick={close}>
                  {t("similar.keptGroups")}
                </Link>
                {administrator ? (
                  <Link to="/admin/$section" params={{ section: "duplicates" }} role="menuitem" className={menuEntry} onClick={close}>
                    {t("similar.settings")}
                  </Link>
                ) : null}
              </>
            )}
          </Menu>
        </div>
      </PageBar>
      <div className={body}>
        {wide ? null : segments}
        <StateLine
          state={state}
          action={
            administrator && state.state !== "done" ? (
              <Link to="/admin/$section" params={{ section: "duplicates" }} className="inline-flex min-h-11 items-center px-2 font-medium text-accent rail:pointer-fine:min-h-7">
                {t("similar.settingsShort")}
              </Link>
            ) : undefined
          }
        />
        {kind === "shots" ? <p className="m-0 text-muted">{t("similar.shotsNote")}</p> : null}
        {first !== undefined && (show === null ? groups.length > 0 : ticked.length > 0) ? (
          <ManyBar
            slug={slug}
            kind={kind}
            only={only}
            page={first}
            ticked={ticked}
            filter={wide ? null : narrow}
            onUntick={() => setTicks({ list, keys: NONE })}
          />
        ) : null}
        <RunResult slug={slug} onShow={(assets) => setShow({ list, kind: run?.kind ?? kind, assets })} />
        {groupsShown()}
        {more ? <div ref={sentinel} aria-hidden="true" className="h-px" /> : null}
        {show === null && isFetchNextPageError ? (
          <div className="flex flex-col items-start gap-3 py-4">
            <ErrorText error={query.error} />
            <Button onClick={() => void fetchNextPage()}>{t("common.tryAgain")}</Button>
          </div>
        ) : null}
      </div>
    </main>
  );
}
