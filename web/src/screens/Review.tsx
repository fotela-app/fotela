// Naming the people of a library by answering questions, one at a time, from the keyboard: "Is this Mum?" Y or N;
// "Who is this?" a name. Each answer goes into the outbox and the next question shows at once.
import { Link } from "@tanstack/react-router";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { opId } from "../api/opId";
import { useFaceQueue, useFaces, usePersons } from "../api/queries";
import type { NamedPerson } from "../api/shapes";
import { cropUrl, faceKey, forgetOf, recordsOf, undoOf, type Answer, type Face } from "../faces/answers";
import { FaceCrop } from "../faces/FaceCrop";
import { useOutbox } from "../faces/outbox";
import { PersonPicker, type Pick } from "../faces/PersonPicker";
import {
  answered,
  countOf,
  dismissed,
  isOpen,
  moved,
  passed,
  pinned,
  placeOf,
  questionsOf,
  shownOf,
  startReview,
  statusOf,
  undone,
  unmatchedOf,
  type Group,
  type Kind,
  type Mode,
  type Question,
  type Review as ReviewState,
  type Status as ReviewStatus,
  type Suggestion,
  type Unmatched,
} from "../faces/review";
import { Unsaved } from "../faces/Unsaved";
import { formatNumber, t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { BackIcon, BusyIcon, Button, CheckIcon, circle, NextIcon, PageBar } from "../ui";
import { facesHidden } from "./People";

/** The face asked about, on screen; a face of a group; a face alike the one asked about. */
const BIG = 224;
const SMALL = 88;
const ALIKE = 64;
/** How many of the next faces are fetched ahead, so that the next question shows at once. */
const AHEAD = 3;

/** The lists of questions, in the order of their tabs. */
const LISTS: readonly { mode: Exclude<Kind, "skipped">; label: "faces.tabSuggestions" | "faces.tabGroups" | "faces.tabFew" }[] = [
  { mode: "suggestions", label: "faces.tabSuggestions" },
  { mode: "groups", label: "faces.tabGroups" },
  { mode: "few", label: "faces.tabFew" },
];
/** Every tab, in order: the questions skipped come last, and are never the first shown. */
const TABS = [...LISTS, { mode: "unmatched", label: "faces.tabUnmatched" }, { mode: "skipped", label: "faces.tabSkipped" }] as const;

/** The page's width from which the tabs stand in the toolbar, beside the title; narrower, they are under it. */
const TABS_IN_BAR = 860;

/** A field takes the letters for itself. */
function typing(target: EventTarget | null): boolean {
  return target instanceof HTMLElement && (target.isContentEditable || ["INPUT", "TEXTAREA", "SELECT"].includes(target.tagName));
}

/** A key shown on its button where there is a keyboard; the button says it to a screen reader as `aria-keyshortcuts`. */
function Key({ children }: { children: ReactNode }) {
  return (
    <kbd aria-hidden="true" className="hidden rounded border border-current px-1.5 font-sans text-xs opacity-65 rail:inline">
      {children}
    </kbd>
  );
}

function Tab({ active, count, onClick, children }: { active: boolean; count: number; onClick(): void; children: ReactNode }) {
  return (
    <button
      type="button"
      aria-pressed={active}
      onClick={onClick}
      // The border is for a theme of forced colours, which draws no ground.
      className="inline-flex min-h-11 flex-auto cursor-pointer items-center justify-center gap-1.5 rounded-full border border-transparent bg-transparent px-2 whitespace-nowrap text-muted rail:px-3 hover:text-ink aria-pressed:bg-raised aria-pressed:font-semibold aria-pressed:text-ink aria-pressed:shadow-raised rail:flex-none rail:pointer-fine:min-h-7"
    >
      {children}
      <span data-format className="text-xs font-normal text-muted">
        {formatNumber(count)}
      </span>
    </button>
  );
}

/** Faces to answer together, each ticked until unticked. */
function Ticked({
  faces,
  size,
  unticked,
  onToggle,
  centred = false,
}: {
  faces: readonly Face[];
  size: number;
  unticked: ReadonlySet<string>;
  onToggle(key: string): void;
  centred?: boolean;
}) {
  // Under a question in the middle of the page the faces are in the middle too; else they stand in columns from the left.
  const columns = centred ? `repeat(auto-fit, ${size / 16}rem)` : `repeat(auto-fill, minmax(${size / 16}rem, 1fr))`;
  return (
    <ul className="m-0 grid list-none justify-center gap-3 p-0" style={{ gridTemplateColumns: columns }}>
      {faces.map((face, index) => {
        const key = faceKey(face);
        const ticked = !unticked.has(key);
        return (
          <li key={key} className="flex justify-center">
            <label className="relative flex cursor-pointer flex-col items-center">
              <FaceCrop face={face} size={size} className={ticked ? "" : "opacity-35 grayscale"} />
              <input
                type="checkbox"
                checked={ticked}
                onChange={() => onToggle(key)}
                aria-label={t("faces.faceLabel", { number: index + 1 })}
                className="absolute top-0 right-0 size-6 accent-accent"
              />
            </label>
          </li>
        );
      })}
    </ul>
  );
}

/**
 * "Is this Mum?": the face, large, with the person's cover and name beside it; below, small, the faces near-identical
 * to it, which the answer answers too unless unticked.
 */
function SuggestionQuestion({
  question,
  person,
  unticked,
  onToggle,
}: {
  question: Suggestion;
  person: NamedPerson | undefined;
  unticked: ReadonlySet<string>;
  onToggle(key: string): void;
}) {
  return (
    <div className="flex flex-col items-center gap-4">
      <div className="flex flex-wrap items-center justify-center gap-6">
        <FaceCrop face={question.face} size={BIG} className="shadow-panel" />
        <div className="flex flex-col items-center gap-2">
          <FaceCrop face={person?.cover} size={72} />
          <span translate="no" className="max-w-40 break-words text-center font-semibold">
            {question.name}
          </span>
          {person !== undefined ? (
            <span data-format className="text-sm text-muted">
              {t("faces.photos", { count: person.faces })}
            </span>
          ) : null}
        </div>
      </div>
      <h2 className="m-0 text-center text-xl break-words">{t("faces.isThis", { name: question.name })}</h2>
      {question.alike.length > 0 ? (
        <div className="flex w-full flex-col items-center gap-2">
          <p data-format className="m-0 text-center text-muted">
            {t("faces.alike", { count: question.alike.length })} {t("faces.alikeHow")}
          </p>
          <div className="w-full">
            <Ticked faces={question.alike} size={ALIKE} unticked={unticked} onToggle={onToggle} centred />
          </div>
        </div>
      ) : null}
    </div>
  );
}

/** "Who is this?": the group's faces, each ticked until unticked, and a name. */
function GroupQuestion({
  question,
  people,
  unticked,
  onToggle,
  onName,
  problem,
}: {
  question: Group;
  people: readonly NamedPerson[];
  unticked: ReadonlySet<string>;
  onToggle(key: string): void;
  onName(pick: Pick): void;
  problem: string | null;
}) {
  return (
    <div className="flex min-w-0 flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 className="m-0 text-xl">{t("faces.whoIsThis")}</h2>
        <p data-format className="m-0 text-muted">
          {question.size > question.faces.length
            ? t("faces.groupShown", { shown: question.faces.length, size: question.size })
            : t("faces.groupFaces", { count: question.faces.length })}{" "}
          {t("faces.groupHow")}
        </p>
      </div>
      <Ticked faces={question.faces} size={SMALL} unticked={unticked} onToggle={onToggle} />
      <div className="max-w-100">
        <PersonPicker key={question.key} people={people} label={t("faces.name")} allowNew autoFocus onPick={onName} />
      </div>
      {problem !== null ? <p className="m-0 text-danger">{problem}</p> : null}
    </div>
  );
}

/**
 * What the review is doing while this list has nothing to ask: checking, with a mark that turns (still when the system
 * asks for less motion), and what it checks; or finished, with a still mark.
 */
function Status({ status }: { status: ReviewStatus }) {
  const checking = status.kind !== "finished";
  return (
    <output aria-busy={checking} className="flex flex-col items-center gap-2">
      <span className={`flex size-12 items-center justify-center rounded-full ${checking ? "text-accent" : "bg-tint text-tint-ink"}`}>
        {checking ? <BusyIcon size={32} /> : <CheckIcon size={24} />}
      </span>
      {status.kind === "finding" ? (
        <>
          <p data-format className="m-0 text-lg">
            {t("faces.finding", { done: status.done, total: status.total })}
          </p>
          <p className="m-0 text-muted">{t("faces.findingHow")}</p>
        </>
      ) : status.kind === "updating" ? (
        <p className="m-0 text-lg">{t("faces.updating")}</p>
      ) : (
        <>
          <p className="m-0 text-lg">{t("faces.finished")}</p>
          {status.checked !== null ? (
            <p data-format className="m-0 text-muted">
              {t("faces.allChecked", { count: status.checked })}
            </p>
          ) : null}
        </>
      )}
    </output>
  );
}

function UnmatchedList({ slug, entries, people, onForget }: { slug: string; entries: readonly Unmatched[]; people: readonly NamedPerson[]; onForget(entry: Unmatched): void }) {
  if (entries.length === 0) return <p className="m-0">{t("faces.nothingUnmatched")}</p>;
  return (
    <div className="flex flex-col gap-4">
      <p className="m-0 max-w-[68ch] text-muted">{t("faces.unmatchedLead")}</p>
      <ul className="m-0 flex list-none flex-col gap-3 p-0">
        {entries.map((entry) => {
          const name = people.find((one) => one.person_id === entry.person_id)?.name ?? t("faces.removedPerson");
          const said =
            entry.verdict === "assign"
              ? t("faces.unmatchedAssign", { name })
              : entry.verdict === "reject"
                ? t("faces.unmatchedReject", { name })
                : t("faces.unmatchedOther", { name });
          return (
            <li key={entry.key} className="flex min-w-0 flex-wrap items-center gap-3 rounded-xl bg-group p-3">
              <FaceCrop face={entry.face} size={56} />
              <span className="min-w-0 flex-1 basis-32 break-words">{said}</span>
              <Link
                to="/photos/$slug/$assetId"
                params={{ slug, assetId: entry.face.asset }}
                className="inline-flex min-h-11 items-center rounded-full border border-transparent bg-pressed px-4 font-medium no-underline hover:bg-[linear-gradient(var(--hover),var(--hover))] rail:pointer-fine:min-h-7 rail:pointer-fine:px-3.25"
              >
                {t("faces.openPhoto")}
              </Link>
              <Button onClick={() => onForget(entry)}>{t("faces.forget")}</Button>
            </li>
          );
        })}
      </ul>
    </div>
  );
}

/** The questions of a library's faces, for whoever may name people in it. */
export function Review({ slug, writer }: { slug: string; writer: boolean }) {
  const faces = useFaces(slug, { poll: true, enabled: writer });
  const on = writer && faces.data?.enabled === true;
  const queue = useFaceQueue(slug, { enabled: on, finding: faces.data?.progress.running === true });
  const people = usePersons(slug, { enabled: on });
  const outbox = useOutbox();
  const [review, setReview] = useState<ReviewState>(startReview);
  // Every change goes through here and is read from here at once: two keys pressed before the page draws again must
  // not answer the same face twice.
  const latestReview = useRef(review);
  const update = (change: (now: ReviewState) => ReviewState) => {
    const next = change(latestReview.current);
    if (next === latestReview.current) return;
    latestReview.current = next;
    setReview(next);
  };
  // The faces of the question shown (a group's, or those alike a suggestion's face) that are not the same person; another
  // question starts with all of its faces ticked.
  const [unticked, setUnticked] = useState<{ key: string; faces: ReadonlySet<string> }>({ key: "", faces: new Set() });
  const [problem, setProblem] = useState<string | null>(null);
  // Five tabs need room beside the title, and the sidebar takes some: the page's own width says, not the window's.
  const [tabsInBar, setTabsInBar] = useState(() => window.innerWidth >= TABS_IN_BAR);
  const measure = useCallback((page: HTMLElement | null) => {
    if (page === null || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (width !== undefined) setTabsInBar(width >= TABS_IN_BAR);
    });
    observer.observe(page);
    return () => observer.disconnect();
  }, []);

  const kinds: readonly Kind[] = [...LISTS.map((one) => one.mode), "skipped"];
  const lists = Object.fromEntries(kinds.map((one) => [one, questionsOf(queue.data, one, review.hidden, review.back)])) as Record<Kind, Question[]>;
  const unmatched = unmatchedOf(queue.data, review.hidden);
  const mode: Mode = review.mode ?? LISTS.find((one) => lists[one.mode].length > 0)?.mode ?? (unmatched.length > 0 ? "unmatched" : "suggestions");
  const list: readonly Question[] = mode === "unmatched" ? [] : lists[mode];
  const shown = mode === "unmatched" ? undefined : shownOf(list, review.at[mode], review.hidden);
  const known = people.data ?? [];
  const untickedHere = shown !== undefined && unticked.key === shown.key ? unticked.faces : new Set<string>();

  // The question on screen stays there, as it is, when the queue is read again.
  const shownKey = shown?.key;
  const latestUpdate = useRef(update);
  const latestShown = useRef(shown);
  useEffect(() => {
    latestUpdate.current = update;
    latestShown.current = shown;
  });
  useEffect(() => {
    const question = latestShown.current;
    if (question !== undefined && mode !== "unmatched") latestUpdate.current((now) => pinned(now, mode, question));
  }, [shownKey, mode]);

  const give = (question: Question, answer: Answer) => {
    // Already answered: a second key before the next question was drawn.
    if (!isOpen(question, latestReview.current.hidden)) return;
    setProblem(null);
    outbox.send(slug, recordsOf(answer));
    update((now) => answered(now, list, question, answer));
  };
  const undo = () => {
    const last = latestReview.current.done.at(-1);
    if (last === undefined) return;
    setProblem(null);
    // An answer given to a skipped question ended its skip: taking it back skips it again.
    outbox.send(slug, undoOf(last.answer, last.question.mode === "skipped"));
    update(undone);
  };
  /**
   * S: the question to be asked again later, in the list of those skipped (a group's faces still ticked); there, the
   * next question, recording nothing.
   */
  const skip = (question: Question) => {
    if (mode === "skipped") return update((now) => passed(now, list, "skipped"));
    const faces = question.kind === "group" ? ticked(question) : answering(question);
    if (faces.length === 0) return setProblem(t("faces.noneTicked"));
    give(question, { verdict: "skip", faces });
  };
  const move = (by: -1 | 1) => {
    if (mode !== "unmatched") update((now) => moved(now, list, mode, by));
  };
  const ticked = (group: Group) => group.faces.filter((face) => !untickedHere.has(faceKey(face)));
  /** A suggestion's face and those alike it still ticked: what Y, N and X answer. */
  const answering = (question: Suggestion) => [question.face, ...question.alike.filter((face) => !untickedHere.has(faceKey(face)))];
  const toggle = (key: string) => {
    if (shown === undefined) return;
    const next = new Set(untickedHere);
    if (next.has(key)) next.delete(key);
    else next.add(key);
    setUnticked({ key: shown.key, faces: next });
  };
  const ignoreGroup = (group: Group) => {
    const faces = ticked(group);
    if (faces.length === 0) return setProblem(t("faces.noneTicked"));
    give(group, { verdict: "notFace", faces });
  };
  const nameGroup = (group: Group, pick: Pick) => {
    const faces = ticked(group);
    if (faces.length === 0) return setProblem(t("faces.noneTicked"));
    give(
      group,
      "person" in pick
        ? { verdict: "name", person_id: pick.person.person_id, name: pick.person.name, created: false, faces }
        : // A new person's id is made with the answer; its resends carry it unchanged.
          { verdict: "name", person_id: opId(), name: pick.name, created: true, faces },
    );
  };

  // One listener for the page; it reads what the latest render gave it.
  const onKey = (event: KeyboardEvent) => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.repeat) return;
    if (typing(event.target) || document.querySelector("dialog[open]") !== null) return;
    const key = event.key.toLowerCase();
    const act = (run: () => void) => {
      event.preventDefault();
      run();
    };
    if (key === "z") return act(undo);
    if (key === "j") return act(() => move(1));
    if (key === "k") return act(() => move(-1));
    if (shown === undefined) return;
    if (key === "s") return act(() => skip(shown));
    if (shown.kind === "group") {
      if (key === "x") act(() => ignoreGroup(shown));
      return;
    }
    if (key === "y") return act(() => give(shown, { verdict: "yes", person_id: shown.person_id, faces: answering(shown) }));
    if (key === "n") return act(() => give(shown, { verdict: "no", person_id: shown.person_id, faces: answering(shown) }));
    if (key === "x") return act(() => give(shown, { verdict: "notFace", faces: answering(shown) }));
  };
  const latest = useRef(onKey);
  useEffect(() => {
    latest.current = onKey;
  });
  useEffect(() => {
    const listener = (event: KeyboardEvent) => latest.current(event);
    document.addEventListener("keydown", listener);
    return () => document.removeEventListener("keydown", listener);
  }, []);

  if (!writer || facesHidden(faces)) return <NotFound />;
  if (faces.data === undefined) return faces.isError ? <ErrorPage error={faces.error} onRetry={() => void faces.refetch()} /> : <LoadingPage />;

  // The server's counts of the whole lists, less what this visit answered: they drop with each answer.
  const counted = (one: Mode) => countOf(queue.data, one, review, faces.data.counts[one]);
  const setMode = (next: Mode) => update((now) => ({ ...now, mode: next }));
  const position = shown === undefined ? -1 : placeOf(list, shown);
  // The crops of the next questions, at the sizes they will be shown, asked for now: the browser keeps them for then.
  const ahead = list
    .slice(position + 1, position + 1 + AHEAD)
    .flatMap((one) =>
      one.kind === "suggestion"
        ? [cropUrl(one.face, BIG * 2), ...one.alike.map((face) => cropUrl(face, ALIKE * 2))]
        : one.faces.slice(0, 8).map((face) => cropUrl(face, SMALL * 2)),
    );
  // What the review is doing when this list has nothing to ask, from what the page already holds.
  const status = statusOf({
    progress: faces.data.progress,
    current: queue.data?.current,
    sending: outbox.state.waiting > 0 && outbox.state.stopped === null,
    sentAt: outbox.state.sentAt,
    readAt: queue.dataUpdatedAt,
  });
  // The first other tab with questions left.
  const elsewhere = TABS.map((one) => ({ ...one, count: counted(one.mode) })).find((one) => one.mode !== mode && one.count > 0);
  const empty = queue.data !== undefined && mode !== "unmatched" && shown === undefined;

  const answerBar =
    shown === undefined ? null : (
      <div className="sticky bottom-[calc(3.5rem+env(safe-area-inset-bottom))] z-10 -mx-3.5 flex flex-col gap-2 border-t border-line bg-bg px-3.5 py-3 rail:static rail:mx-0 rail:border-0 rail:bg-transparent rail:px-0">
        {shown.kind === "suggestion" ? (
          <div className="flex gap-3 rail:justify-center">
            <Button
              variant="go"
              aria-keyshortcuts="Y"
              className="min-h-14 flex-1 text-lg rail:min-h-11 rail:flex-none rail:text-base rail:pointer-fine:min-h-8!"
              onClick={() => give(shown, { verdict: "yes", person_id: shown.person_id, faces: answering(shown) })}
            >
              {t("faces.yes")} <Key>{t("faces.keyYes")}</Key>
            </Button>
            <Button
              aria-keyshortcuts="N"
              className="min-h-14 flex-1 text-lg rail:min-h-11 rail:flex-none rail:text-base rail:pointer-fine:min-h-8!"
              onClick={() => give(shown, { verdict: "no", person_id: shown.person_id, faces: answering(shown) })}
            >
              {t("faces.no")} <Key>{t("faces.keyNo")}</Key>
            </Button>
          </div>
        ) : null}
        <div className="flex flex-wrap gap-2 rail:justify-center">
          <Button aria-keyshortcuts="S" className="rail:pointer-fine:min-h-8!" onClick={() => skip(shown)}>
            {t("faces.skip")} <Key>{t("faces.keySkip")}</Key>
          </Button>
          <Button
            aria-keyshortcuts="X"
            className="rail:pointer-fine:min-h-8!"
            onClick={() => (shown.kind === "group" ? ignoreGroup(shown) : give(shown, { verdict: "notFace", faces: answering(shown) }))}
          >
            {shown.kind === "group" ? t("faces.dontKnow") : t("faces.notAFace")} <Key>{t("faces.keyNotAFace")}</Key>
          </Button>
          <Button aria-keyshortcuts="Z" className="rail:pointer-fine:min-h-8!" disabled={review.done.length === 0} onClick={undo}>
            {t("faces.undo")} <Key>{t("faces.keyUndo")}</Key>
          </Button>
        </div>
      </div>
    );

  // The tabs are drawn once, in one of two places.
  const tabs = (
    <div className={`flex flex-wrap gap-0.5 rounded-[1.4375rem] bg-field p-0.5 ${tabsInBar ? "flex-none" : "rail:self-center"}`}>
      {LISTS.map((one) => (
        <Tab key={one.mode} active={mode === one.mode} count={counted(one.mode)} onClick={() => setMode(one.mode)}>
          {t(one.label)}
        </Tab>
      ))}
      {counted("unmatched") > 0 || unmatched.length > 0 ? (
        <Tab active={mode === "unmatched"} count={counted("unmatched")} onClick={() => setMode("unmatched")}>
          {t("faces.tabUnmatched")}
        </Tab>
      ) : null}
      {counted("skipped") > 0 || lists.skipped.length > 0 || mode === "skipped" ? (
        <Tab active={mode === "skipped"} count={counted("skipped")} onClick={() => setMode("skipped")}>
          {t("faces.tabSkipped")}
        </Tab>
      ) : null}
    </div>
  );
  const { done, total, running } = faces.data.progress;

  return (
    <main ref={measure}>
      <PageBar
        heading={{
          title: t("faces.review"),
          // While a list has nothing to ask, its status says how far finding has got.
          subtitle: running && !empty ? t("faces.finding", { done, total }) : undefined,
          back: (
            <Link to="/people/$slug" params={{ slug }} aria-label={t("faces.backToPeople")} title={t("faces.backToPeople")} className={circle}>
              <BackIcon size={18} />
            </Link>
          ),
          actions: tabsInBar ? tabs : undefined,
        }}
      />
      <div className="px-3.5 pt-2 pb-8 rail:px-5">
        <div className="mx-auto flex max-w-160 flex-col gap-4">
          {tabsInBar ? null : tabs}
          <Unsaved />
          {queue.data === undefined ? (
            queue.isError ? (
              <div className="flex flex-col items-start gap-4">
                <ErrorText error={queue.error} />
                <Button onClick={() => void queue.refetch()}>{t("common.tryAgain")}</Button>
              </div>
            ) : (
              <p aria-busy="true">{t("common.loading")}</p>
            )
          ) : mode === "unmatched" ? (
            <UnmatchedList
              slug={slug}
              entries={unmatched}
              people={known}
              onForget={(entry) => {
                outbox.send(slug, forgetOf(entry.person_id, entry.face));
                update((now) => dismissed(now, entry.key));
              }}
            />
          ) : shown === undefined ? (
            <div className="flex flex-col items-center gap-4 py-8 text-center">
              <Status status={status} />
              {elsewhere !== undefined ? (
                <div className="flex flex-col items-center gap-2">
                  <p className="m-0">{t("faces.elsewhere")}</p>
                  <Button onClick={() => setMode(elsewhere.mode)}>
                    {t("faces.goTo", { list: t(elsewhere.label) })}{" "}
                    <span data-format className="text-sm text-muted">
                      {formatNumber(elsewhere.count)}
                    </span>
                  </Button>
                </div>
              ) : null}
              {review.done.length > 0 ? <Button onClick={undo}>{t("faces.undo")}</Button> : null}
            </div>
          ) : (
            <section aria-live="polite" className="flex min-w-0 flex-col gap-4">
              {shown.kind === "suggestion" ? (
                <SuggestionQuestion
                  key={shown.key}
                  question={shown}
                  person={known.find((one) => one.person_id === shown.person_id)}
                  unticked={untickedHere}
                  onToggle={toggle}
                />
              ) : (
                <GroupQuestion
                  question={shown}
                  people={known}
                  unticked={untickedHere}
                  problem={problem}
                  onToggle={toggle}
                  onName={(pick) => nameGroup(shown, pick)}
                />
              )}
              {answerBar}
              <div className="flex flex-wrap items-center justify-between gap-2 text-sm text-muted">
                <div className="flex items-center gap-1">
                  <Button variant="bare" aria-keyshortcuts="K" disabled={position <= 0} onClick={() => move(-1)} aria-label={t("faces.previous")} title={t("faces.previous")}>
                    <BackIcon size={18} />
                  </Button>
                  <Button variant="bare" aria-keyshortcuts="J" disabled={position >= list.length - 1} onClick={() => move(1)} aria-label={t("faces.next")} title={t("faces.next")}>
                    <NextIcon size={18} />
                  </Button>
                  <span className="hidden items-center gap-1 rail:inline-flex">
                    <Key>{t("faces.keyMove")}</Key> {t("faces.keyMoveLabel")}
                  </span>
                </div>
                {review.done.length > 0 ? <span data-format>{t("faces.answered", { count: review.done.length })}</span> : null}
              </div>
              <div hidden>
                {ahead.map((url) => (
                  <img key={url} src={url} alt="" />
                ))}
              </div>
            </section>
          )}
        </div>
      </div>
    </main>
  );
}
