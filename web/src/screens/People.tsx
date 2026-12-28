import { Link } from "@tanstack/react-router";
import { ApiError } from "../api/client";
import { useFaces, usePersons } from "../api/queries";
import type { FacesState } from "../api/shapes";
import { formatNumber, t } from "../i18n";
import { FaceCrop } from "../faces/FaceCrop";
import { relationWord } from "./family/relation";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { Button, goLink, PageBar, progressBar } from "../ui";

/** How many questions wait for an answer; those skipped are not counted, being left for later. */
export const openQuestions = (state: FacesState): number => state.counts.suggestions + state.counts.groups + state.counts.few + state.counts.unmatched;

/** While faces are being found: how far, in words and as a bar. */
export function Finding({ state }: { state: FacesState }) {
  const { done, total, running } = state.progress;
  if (!running) return null;
  return (
    <div className="flex min-w-0 flex-col gap-2 rounded-xl bg-group px-3.5 py-2.5">
      <p data-format className="m-0">
        {t("faces.finding", { done, total })}
      </p>
      <progress max={Math.max(total, 1)} value={Math.min(done, total)} className={`${progressBar} w-full`} aria-label={t("faces.finding", { done, total })} />
    </div>
  );
}

/** A face state that says faces are not shown here: off, or not for this account (404). */
export function facesHidden(query: { data?: FacesState; error: unknown }): boolean {
  if (query.data !== undefined) return !query.data.enabled;
  return query.error instanceof ApiError && query.error.kind === "answer" && query.error.status === 404;
}

/** The named people of a library as round faces with their names and counts, most photos first. */
export function People({ slug, writer }: { slug: string; writer: boolean }) {
  const faces = useFaces(slug, { poll: true });
  const on = faces.data?.enabled === true;
  const people = usePersons(slug, { enabled: on });
  if (facesHidden(faces)) return <NotFound />;
  if (faces.data === undefined) return faces.isError ? <ErrorPage error={faces.error} onRetry={() => void faces.refetch()} /> : <LoadingPage />;
  const open = openQuestions(faces.data);
  const review =
    writer && (open > 0 || faces.data.counts.skipped > 0) ? (
      // The page's main button, as high as the toolbar's other controls.
      <Link to="/faces/$slug" params={{ slug }} className={`${goLink} flex-none whitespace-nowrap rail:pointer-fine:min-h-8!`}>
        {t("faces.review")}
        {open > 0 ? (
          <span data-format className="rounded-full bg-surface px-2 text-xs text-ink" aria-label={t("faces.questions", { count: open })}>
            {formatNumber(open)}
          </span>
        ) : null}
      </Link>
    ) : undefined;
  return (
    <main>
      <PageBar heading={{ title: t("faces.people"), actions: review }} />
      <div className="flex flex-col gap-4 px-3.5 pt-2 pb-8 rail:px-5">
        <Finding state={faces.data} />
        {people.data === undefined ? (
          people.isError ? (
            <div className="flex flex-col items-center gap-3 py-16 text-center text-muted">
              <ErrorText error={people.error} />
              <Button onClick={() => void people.refetch()}>{t("common.tryAgain")}</Button>
            </div>
          ) : (
            <p aria-busy="true" className="m-0 py-16 text-center text-muted">
              {t("common.loading")}
            </p>
          )
        ) : people.data.length === 0 ? (
          <div className="flex flex-col items-center gap-1 py-16 text-center text-muted">
            <p className="m-0">{t("faces.emptyPeople")}</p>
            <p className="m-0">{writer && open > 0 ? t("faces.emptyPeopleHow") : t("faces.emptyPeopleWait")}</p>
          </div>
        ) : (
          <ul className="m-0 grid list-none grid-cols-[repeat(auto-fill,minmax(132px,1fr))] gap-x-3 gap-y-4.5 p-0 rail:gap-x-4.5 rail:gap-y-5.5">
            {people.data.map((person) => {
              const word = person.member === undefined ? null : relationWord(person.member.relation, person.member.gender);
              return (
                <li key={person.person_id} className="min-w-0">
                  <Link
                    to="/people/$slug/$personId"
                    params={{ slug, personId: person.person_id }}
                    className="group flex min-w-0 flex-col items-center gap-1.75 rounded-[10px] text-center no-underline focus-visible:outline-offset-4"
                  >
                    <FaceCrop face={person.cover} size={120} className="group-hover:brightness-95" />
                    <span className="flex max-w-full min-w-0 flex-col">
                      <span translate="no" className="min-w-0 font-semibold break-words group-hover:underline">
                        {person.name}
                      </span>
                      {word !== null ? <span className="min-w-0 text-xs break-words text-muted">{word}</span> : null}
                      <span data-format className="text-xs text-muted">
                        {t("faces.photos", { count: person.faces })}
                      </span>
                    </span>
                  </Link>
                </li>
              );
            })}
          </ul>
        )}
      </div>
    </main>
  );
}
