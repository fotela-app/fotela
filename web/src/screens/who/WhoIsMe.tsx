// "Is one of these you?": the people found in the libraries the viewer may organise, to say which is them.
import { useCallback, useEffect, useRef, useState } from "react";
import { useChangeMember, useFaces, useFamily, useLibraries, useOp, useOwnMember, usePersons } from "../../api/queries";
import type { Library, NamedPerson } from "../../api/shapes";
import { FaceCrop } from "../../faces/FaceCrop";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button } from "../../ui";

const NONE: NamedPerson[] = [];

/** Reports the people of one library once they are known; a library without faces for this account reports none. */
export function PeopleSource({ library, report }: { library: Library; report(slug: string, people: NamedPerson[]): void }) {
  const faces = useFaces(library.slug);
  const on = faces.data?.enabled === true;
  const people = usePersons(library.slug, { enabled: on });
  const list = on ? people.data : undefined;
  const known = list !== undefined || (!faces.isPending && !on) || (on && people.isError);
  const slug = library.slug;
  useEffect(() => {
    if (known) report(slug, list ?? NONE);
  }, [known, list, slug, report]);
  return null;
}

/** What each library's source has reported, kept by slug. */
export function useReports(): [Record<string, NamedPerson[]>, (slug: string, people: NamedPerson[]) => void] {
  const [reports, setReports] = useState<Record<string, NamedPerson[]>>({});
  const report = useCallback((slug: string, people: NamedPerson[]) => setReports((now) => (now[slug] === people ? now : { ...now, [slug]: people })), []);
  return [reports, report];
}

type Candidate = { library: Library; person: NamedPerson };

function Choice({ candidate, me, chosen, many, busy, onPicked, onError, onBusy }: { candidate: Candidate; me: string | undefined; chosen: boolean; many: boolean; busy: boolean; onPicked(): void; onError(error: unknown): void; onBusy(busy: boolean): void }) {
  const { library, person } = candidate;
  const own = useOwnMember();
  const op = useOp(library.slug);
  const change = useChangeMember();
  async function choose() {
    onBusy(true);
    try {
      const id = me ?? (await own.mutateAsync())?.me;
      if (id === undefined) throw new Error("no member");
      await op.mutateAsync({ op: "person.link", args: { person_id: person.person_id, member_id: id } });
      if (person.cover !== undefined) {
        await change.mutateAsync({ id, picture: { library_id: library.library_id, asset_id: person.cover.asset, box: person.cover.box } });
      }
    } catch (error) {
      onError(error);
      onBusy(false);
      return;
    }
    onBusy(false);
    onPicked();
  }
  return (
    <li>
      <button
        type="button"
        disabled={busy}
        aria-pressed={chosen}
        onClick={() => void choose()}
        className="flex min-h-11 w-full min-w-0 cursor-pointer flex-col items-center gap-2 rounded-xl border-0 bg-transparent p-2 text-base text-ink hover:bg-hover"
      >
        {/* The ring is an outline, which forced colours draw too. */}
        <FaceCrop face={person.cover} size={88} className={chosen ? "outline-3 outline-offset-2 outline-accent" : ""} />
        <span translate="no" className="max-w-full break-words font-semibold">
          {person.name}
        </span>
        {many ? (
          <span translate="no" className="max-w-full break-words text-sm text-muted">
            {library.name}
          </span>
        ) : null}
      </button>
    </li>
  );
}

export function WhoIsMe({ onDone }: { onDone(): void }) {
  const libraries = useLibraries();
  const family = useFamily();
  const [reports, report] = useReports();
  const [error, setError] = useState<unknown>(null);
  const [busy, setBusy] = useState(false);
  const done = useRef(false);
  const me = family.data?.me;
  const organising = (libraries.data ?? []).filter((library) => library.level === "owner" || library.level === "writer");
  const loaded = libraries.data !== undefined && !family.isPending && organising.every((library) => reports[library.slug] !== undefined);
  const candidates: Candidate[] = organising
    .flatMap((library) => (reports[library.slug] ?? NONE).map((person) => ({ library, person })))
    .filter(({ person }) => person.member === undefined || person.member.member_id === me)
    .sort((a, b) => b.person.faces - a.person.faces)
    .slice(0, 24);
  const empty = loaded && candidates.length === 0;
  useEffect(() => {
    if (empty && !done.current) {
      done.current = true;
      onDone();
    }
  }, [empty, onDone]);
  const sources = organising.map((library) => <PeopleSource key={library.slug} library={library} report={report} />);
  if (!loaded || empty) return <>{sources}</>;
  return (
    <section className="flex min-w-0 flex-col gap-4">
      {sources}
      <h2 className="text-md font-semibold">{t("who.title")}</h2>
      <p className="text-muted">{t("who.lead")}</p>
      <ul className="m-0 grid list-none grid-cols-[repeat(auto-fill,minmax(6.5rem,1fr))] items-start gap-2 p-0">
        {candidates.map((candidate) => (
          <Choice
            key={`${candidate.library.slug}/${candidate.person.person_id}`}
            candidate={candidate}
            me={me}
            chosen={me !== undefined && candidate.person.member?.member_id === me}
            many={organising.length > 1}
            busy={busy}
            onPicked={onDone}
            onError={setError}
            onBusy={setBusy}
          />
        ))}
      </ul>
      <ErrorText error={error} />
      <div>
        <Button onClick={onDone}>{t("who.none")}</Button>
      </div>
    </section>
  );
}
