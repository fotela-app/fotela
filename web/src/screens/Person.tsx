import { Link, useNavigate } from "@tanstack/react-router";
import { Fragment, type ReactNode, useCallback, useState } from "react";
import { useFaces, useFamily, useOp, usePersons } from "../api/queries";
import type { NamedPerson } from "../api/shapes";
import { checkName } from "../faces/answers";
import { FaceCrop } from "../faces/FaceCrop";
import { LinkMember } from "../faces/LinkMember";
import { PersonPicker } from "../faces/PersonPicker";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { BackIcon, Button, Dialog, NextIcon } from "../ui";
import { TitleDialog } from "./Albums";
import { Grid } from "./collection/Grid";
import { relationWord } from "./family/relation";
import { facesHidden } from "./People";

/** A person's name as typed, or why it cannot be one. */
const checkPersonName = (name: string): { title: string } | { invalid: string } => {
  const checked = checkName(name);
  if (checked !== null) return { title: checked };
  return { invalid: name.trim() === "" ? t("faces.nameRequired") : t("faces.nameTooLong") };
};

function RenamePerson({ slug, person, onClose }: { slug: string; person: NamedPerson; onClose(): void }) {
  const op = useOp(slug);
  return (
    <TitleDialog
      heading={t("faces.renamePerson")}
      initial={person.name}
      label={t("faces.name")}
      check={checkPersonName}
      action={t("faces.rename")}
      pending={op.isPending}
      error={op.error}
      onClose={onClose}
      submit={async (name) => {
        await op.mutateAsync({ op: "person.rename", args: { person_id: person.person_id, name } });
        onClose();
      }}
    />
  );
}

/** Choose who this person is the same as, then say yes: the page goes on to that person. */
function MergePerson({ slug, person, people, onClose }: { slug: string; person: NamedPerson; people: readonly NamedPerson[]; onClose(): void }) {
  const op = useOp(slug);
  const navigate = useNavigate();
  const [into, setInto] = useState<NamedPerson | null>(null);
  async function merge(target: NamedPerson) {
    try {
      await op.mutateAsync({ op: "person.merge", args: { person_id: person.person_id, into: target.person_id } });
    } catch {
      return; // the error shows under the question
    }
    await navigate({ to: "/people/$slug/$personId", params: { slug, personId: target.person_id }, replace: true });
  }
  return (
    <Dialog title={t("faces.mergePerson", { name: person.name })} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-4">
        {into === null ? (
          <PersonPicker
            people={people.filter((one) => one.person_id !== person.person_id)}
            label={t("faces.mergeInto")}
            allowNew={false}
            autoFocus
            onPick={(pick) => {
              if ("person" in pick) setInto(pick.person);
            }}
          />
        ) : (
          <>
            <div className="flex items-center gap-3">
              <FaceCrop face={person.cover} size={48} />
              <NextIcon size={18} />
              <FaceCrop face={into.cover} size={48} />
            </div>
            <p className="m-0 break-words">{t("faces.mergeAsk", { name: person.name, into: into.name })}</p>
          </>
        )}
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          {into !== null ? (
            <Button variant="go" disabled={op.isPending} onClick={() => void merge(into)}>
              {t("faces.merge")}
            </Button>
          ) : null}
        </div>
        <ErrorText error={op.error} />
      </div>
    </Dialog>
  );
}

function RemovePerson({ slug, person, onLeaving, onClose }: { slug: string; person: NamedPerson; onLeaving(leaving: boolean): void; onClose(): void }) {
  const op = useOp(slug);
  const navigate = useNavigate();
  async function remove() {
    onLeaving(true);
    try {
      await op.mutateAsync({ op: "person.delete", args: { person_id: person.person_id } });
    } catch {
      onLeaving(false);
      return; // the error shows under the question
    }
    await navigate({ to: "/people/$slug", params: { slug } });
  }
  return (
    <Dialog title={t("faces.removePerson")} onClose={onClose}>
      <div className="mt-4 flex flex-col gap-4">
        <p className="m-0 break-words">{t("faces.removeAsk", { name: person.name })}</p>
        <div className="flex flex-wrap justify-end gap-2">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="bad" disabled={op.isPending} onClick={() => void remove()}>
            {t("faces.remove")}
          </Button>
        </div>
        <ErrorText error={op.error} />
      </div>
    </Dialog>
  );
}

/** Who the person is in Family & friends, and for a writer the way to say it again. */
function MemberLine({ slug, person, writer }: { slug: string; person: NamedPerson; writer: boolean }) {
  const family = useFamily();
  const op = useOp(slug);
  const [linking, setLinking] = useState(false);
  const member = person.member;
  if (member === undefined) {
    if (!writer) return null;
    return (
      <div className="flex min-w-0 flex-col items-start gap-2">
        <p className="m-0 break-words text-muted">{t("faces.notLinked")}</p>
        <Button onClick={() => setLinking(true)}>{t("faces.linkTo")}</Button>
        {linking ? <LinkMember slug={slug} person={person} onClose={() => setLinking(false)} /> : null}
      </div>
    );
  }
  const memorial = family.data?.members.find((one) => one.member_id === member.member_id)?.memorial === true;
  const word = relationWord(member.relation, member.gender);
  // An account's name is in "{name}'s account"; a member without one is named when the person in photos is called otherwise.
  const parts: ReactNode[] = [
    member.has_account ? t("faces.account", { name: member.name }) : null,
    !member.has_account && member.name !== person.name ? (
      <span key="name" translate="no">
        {member.name}
      </span>
    ) : null,
    member.has_account ? null : t("faces.noAccount"),
    word,
    memorial ? t("faces.inMemory") : null,
  ].filter((part) => part !== null);
  return (
    <div className="flex min-w-0 flex-col items-start gap-2">
      <p className="m-0 break-words text-muted">
        {parts.map((part, index) => (
          <Fragment key={index}>
            {index > 0 ? t("family.dot") : null}
            {part}
          </Fragment>
        ))}
      </p>
      {writer ? (
        <div className="flex flex-wrap gap-2">
          <Button onClick={() => setLinking(true)}>{t("faces.change")}</Button>
          <Button disabled={op.isPending} onClick={() => op.mutate({ op: "person.unlink", args: { person_id: person.person_id } })}>
            {t("faces.unlink")}
          </Button>
        </div>
      ) : null}
      <ErrorText error={op.error} />
      {linking ? <LinkMember slug={slug} person={person} onClose={() => setLinking(false)} /> : null}
    </div>
  );
}

/** One person: their face, name and count, rename, merge and remove for a writer, and their photos in a grid that can be selected in. */
export function Person({ slug, personId, writer }: { slug: string; personId: string; writer: boolean }) {
  const faces = useFaces(slug);
  const people = usePersons(slug, { enabled: faces.data?.enabled === true });
  // The person as it was when its removal was asked for: their photos are not read again until the people are shown.
  const [leaving, setLeaving] = useState<NamedPerson | null>(null);
  const [dialog, setDialog] = useState<"rename" | "merge" | "remove" | null>(null);
  const link = useCallback(
    (id: string) => ({ to: "/people/$slug/$personId/$assetId", params: { slug, personId, assetId: id } }),
    [slug, personId],
  );
  if (facesHidden(faces)) return <NotFound />;
  if (people.data === undefined) {
    const failed = faces.isError ? faces : people;
    return failed.isError ? <ErrorPage error={failed.error} onRetry={() => void failed.refetch()} /> : <LoadingPage />;
  }
  const person = leaving ?? people.data.find((one) => one.person_id === personId);
  if (person === undefined) {
    // A list read before the person was named does not say they are not there: the list being read again does.
    if (people.isFetching) return <LoadingPage />;
    return <NotFound />;
  }
  const heading = (
    <div className="flex flex-col items-start gap-1 px-4 pt-4 pb-1">
      <Link to="/people/$slug" params={{ slug }} className="inline-flex min-h-11 items-center gap-1 text-muted hover:underline">
        <BackIcon size={18} />
        {t("faces.backToPeople")}
      </Link>
      <div className="flex min-w-0 items-center gap-4">
        <FaceCrop face={person.cover} size={72} />
        <div className="flex min-w-0 flex-col gap-1">
          <h1 translate="no" className="m-0 min-w-0 break-words text-2xl font-semibold">
            {person.name}
          </h1>
          <p data-format className="m-0 text-muted">
            {t("faces.photos", { count: person.faces })}
          </p>
        </div>
      </div>
      <MemberLine slug={slug} person={person} writer={writer} />
      {writer ? (
        <div className="flex flex-wrap gap-2 pt-1">
          <Button onClick={() => setDialog("rename")}>{t("faces.rename")}</Button>
          {people.data.length > 1 ? <Button onClick={() => setDialog("merge")}>{t("faces.merge")}</Button> : null}
          <Button onClick={() => setDialog("remove")}>{t("faces.remove")}</Button>
        </div>
      ) : null}
    </div>
  );
  return (
    <>
      {leaving === null ? (
        <Grid
          slug={slug}
          filter={{ person: personId }}
          // No select-all: the contract has no `assets/ids?person=` (a server that ignored the filter would select the library).
          scope={{ key: `person:${slug}:${personId}`, slug, writer }}
          title={heading}
          empty={t("faces.emptyPerson")}
          link={link}
        />
      ) : (
        <main>{heading}</main>
      )}
      {dialog === "rename" ? <RenamePerson slug={slug} person={person} onClose={() => setDialog(null)} /> : null}
      {dialog === "merge" ? <MergePerson slug={slug} person={person} people={people.data} onClose={() => setDialog(null)} /> : null}
      {dialog === "remove" ? (
        <RemovePerson slug={slug} person={person} onLeaving={(on) => setLeaving(on ? person : null)} onClose={() => setDialog(null)} />
      ) : null}
    </>
  );
}
