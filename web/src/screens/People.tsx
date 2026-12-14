import { Link } from "@tanstack/react-router";
import { ApiError } from "../api/client";
import { useFaces, usePersons } from "../api/queries";
import type { FacesState } from "../api/shapes";
import { formatNumber, t } from "../i18n";
import { FaceCrop } from "../faces/FaceCrop";
import { relationWord } from "./family/relation";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { Button } from "../ui";

/** How many questions wait for an answer; those skipped are not counted, being left for later. */
export const openQuestions = (state: FacesState): number => state.counts.suggestions + state.counts.groups + state.counts.few + state.counts.unmatched;

/** While faces are being found: how far, in words and as a bar. */
export function Finding({ state }: { state: FacesState }) {
  const { done, total, running } = state.progress;
  if (!running) return null;
  return (
    <div className="flex min-w-0 flex-col gap-2 rounded-lg border border-line bg-surface p-3">
      <p data-format className="m-0">
        {t("faces.finding", { done, total })}
      </p>
      <progress max={Math.max(total, 1)} value={Math.min(done, total)} className="h-2 w-full accent-accent" aria-label={t("faces.finding", { done, total })} />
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
  return (
    <main className="mx-auto flex max-w-6xl flex-col gap-4 p-4">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h1 className="m-0 text-2xl font-semibold">{t("faces.people")}</h1>
        {writer && (open > 0 || faces.data.counts.skipped > 0) ? (
          <Link
            to="/faces/$slug"
            params={{ slug }}
            className="inline-flex min-h-11 items-center gap-2 rounded border border-accent bg-accent px-4 font-semibold text-on-accent hover:brightness-110"
          >
            {t("faces.review")}
            {open > 0 ? (
              <span data-format className="rounded-full bg-surface px-2 text-sm text-ink" aria-label={t("faces.questions", { count: open })}>
                {formatNumber(open)}
              </span>
            ) : null}
          </Link>
        ) : null}
      </div>
      <Finding state={faces.data} />
      {people.data === undefined ? (
        people.isError ? (
          <div className="flex flex-col items-start gap-4">
            <ErrorText error={people.error} />
            <Button onClick={() => void people.refetch()}>{t("common.tryAgain")}</Button>
          </div>
        ) : (
          <p aria-busy="true">{t("common.loading")}</p>
        )
      ) : people.data.length === 0 ? (
        <div className="flex flex-col gap-1">
          <p className="m-0">{t("faces.emptyPeople")}</p>
          <p className="m-0 text-muted">{writer && open > 0 ? t("faces.emptyPeopleHow") : t("faces.emptyPeopleWait")}</p>
        </div>
      ) : (
        <ul className="m-0 grid list-none gap-x-4 gap-y-6 p-0" style={{ gridTemplateColumns: "repeat(auto-fill, minmax(min(140px, 100%), 1fr))" }}>
          {people.data.map((person) => (
            <li key={person.person_id} className="min-w-0">
              <Link
                to="/people/$slug/$personId"
                params={{ slug, personId: person.person_id }}
                className="group flex min-w-0 flex-col items-center gap-2 text-center"
              >
                <FaceCrop face={person.cover} size={120} className="group-hover:brightness-95" />
                <span translate="no" className="max-w-full min-w-0 break-words font-semibold group-hover:underline">
                  {person.name}
                </span>
                {person.member !== undefined && relationWord(person.member.relation, person.member.gender) !== null ? (
                  <span className="max-w-full min-w-0 break-words text-sm text-muted">{relationWord(person.member.relation, person.member.gender)}</span>
                ) : null}
                <span data-format className="text-sm text-muted">
                  {t("faces.photos", { count: person.faces })}
                </span>
              </Link>
            </li>
          ))}
        </ul>
      )}
    </main>
  );
}
