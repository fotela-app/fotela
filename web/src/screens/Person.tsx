import { Link, useNavigate } from "@tanstack/react-router";
import { type ReactNode, useCallback, useEffect, useState } from "react";
import { useFaces, useFamily, useOp, usePersons } from "../api/queries";
import type { NamedPerson } from "../api/shapes";
import { checkName } from "../faces/answers";
import { FaceCrop } from "../faces/FaceCrop";
import { LinkMember } from "../faces/LinkMember";
import { PersonPicker } from "../faces/PersonPicker";
import { forgetTakenOut, useComparedAgain, useTakenOut } from "../faces/takenOut";
import { TakenOutLine } from "../faces/TakenOutLine";
import { Unsaved } from "../faces/Unsaved";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { useWide } from "../shell/useWide";
import { BackIcon, Button, capsule, CheckIcon, circle, CloseIcon, Dialog, DotsIcon, FamilyIcon, type Heading, NextIcon, PencilIcon, PeopleIcon, tool, TrashIcon } from "../ui";
import { TitleDialog } from "./Albums";
import { Grid } from "./collection/Grid";
import { CollectionFacts, FACTS } from "./collection/Heading";
import { Toolbar } from "./timeline/Toolbar";
import { Menu, menuEntry } from "./viewer/Menu";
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

/**
 * Who the person is in Family & friends, as facts: "{name}'s account", or the member's name where it differs and "No
 * account"; the relation to the viewer; "In memory". For a writer, a person linked to no one says so.
 */
function memberFacts(person: NamedPerson, writer: boolean, family: ReturnType<typeof useFamily>["data"]): ReactNode[] {
  const member = person.member;
  if (member === undefined) return writer ? [t("faces.notLinked")] : [];
  const memorial = family?.members.find((one) => one.member_id === member.member_id)?.memorial === true;
  return [
    member.has_account ? t("faces.account", { name: member.name }) : null,
    !member.has_account && member.name !== person.name ? <span translate="no">{member.name}</span> : null,
    member.has_account ? null : t("faces.noAccount"),
    relationWord(member.relation, member.gender),
    memorial ? t("faces.inMemory") : null,
  ];
}

/** `?order=unsure`: the photos fotela is least sure of first. */
export function personSearch(search: Record<string, unknown>): { order?: "unsure" | undefined } {
  return { order: search["order"] === "unsure" ? "unsure" : undefined };
}

/** The toolbar of a person being removed is told where the photos start: there are none to place. */
const noTop = () => {};

/**
 * One person: their face and name in the toolbar with what is known of them (how many photos, who they are in Family &
 * friends; under the toolbar on a phone), for a writer "Link to someone" while they are linked to no one and a menu of
 * the order, Rename, Merge, the link and Remove; and their photos in a grid that can be selected in, and taken out of.
 */
export function Person({ slug, personId, writer, order }: { slug: string; personId: string; writer: boolean; order: "unsure" | undefined }) {
  const faces = useFaces(slug);
  const people = usePersons(slug, { enabled: faces.data?.enabled === true });
  const family = useFamily();
  const op = useOp(slug);
  const wide = useWide();
  const navigate = useNavigate();
  const takenOut = useTakenOut().last !== null;
  useComparedAgain(slug, writer && takenOut);
  useEffect(() => forgetTakenOut, [slug, personId]);
  // The person as it was when its removal was asked for: their photos are not read again until the people are shown.
  const [leaving, setLeaving] = useState<NamedPerson | null>(null);
  const [dialog, setDialog] = useState<"rename" | "merge" | "remove" | "link" | null>(null);
  const link = useCallback(
    (id: string) => ({ to: "/people/$slug/$personId/$assetId", params: { slug, personId, assetId: id }, ...(order === undefined ? {} : { search: { order } }) }),
    [slug, personId, order],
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
  const linked = person.member !== undefined;
  const entry = (name: string, icon: ReactNode, onChoose: () => void, close: () => void, danger = false) => (
    <button
      type="button"
      role="menuitem"
      className={danger ? menuEntry.replace("text-ink", "text-danger") : menuEntry}
      onClick={() => {
        close();
        onChoose();
      }}
    >
      {icon}
      {name}
    </button>
  );
  const facts = [t("faces.photos", { count: person.faces }), ...memberFacts(person, writer, family.data)];
  const heading: Heading = {
    title: person.name,
    translate: false,
    subtitle: wide ? <CollectionFacts facts={facts} /> : undefined,
    back: (
      <Link to="/people/$slug" params={{ slug }} aria-label={t("faces.backToPeople")} title={t("faces.backToPeople")} className={circle}>
        <BackIcon size={18} />
      </Link>
    ),
    lead: <FaceCrop face={person.cover} size={24} />,
    actions: writer ? (
      <div className={capsule}>
        {linked ? null : (
          // Its icon alone where the name needs the room.
          <button type="button" onClick={() => setDialog("link")} aria-label={t("faces.linkTo")} title={t("faces.linkTo")} className={tool}>
            <FamilyIcon size={18} />
            <span className="hidden @min-[860px]:inline">{t("faces.linkTo")}</span>
          </button>
        )}
        <Menu label={t("faces.personMenu")} icon={<DotsIcon size={18} />} className={tool}>
          {(close) => (
            <>
              <button
                type="button"
                role="menuitemcheckbox"
                aria-checked={order === "unsure"}
                className={menuEntry}
                onClick={() => {
                  close();
                  void navigate({ to: "/people/$slug/$personId", params: { slug, personId }, search: { order: order === "unsure" ? undefined : "unsure" }, replace: true });
                }}
              >
                {order === "unsure" ? <CheckIcon size={18} /> : <span className="w-4.5" />}
                {t("faces.leastSure")}
              </button>
              {entry(t("faces.rename"), <PencilIcon size={18} />, () => setDialog("rename"), close)}
              {people.data.length > 1 ? entry(t("faces.merge"), <PeopleIcon size={18} />, () => setDialog("merge"), close) : null}
              {linked ? entry(t("faces.change"), <FamilyIcon size={18} />, () => setDialog("link"), close) : null}
              {linked
                ? entry(t("faces.unlink"), <CloseIcon size={18} />, () => op.mutate({ op: "person.unlink", args: { person_id: person.person_id } }), close)
                : null}
              {entry(t("faces.remove"), <TrashIcon size={18} />, () => setDialog("remove"), close, true)}
            </>
          )}
        </Menu>
      </div>
    ) : undefined,
  };
  const under = (
    <div className={FACTS}>
      {wide ? null : <CollectionFacts facts={facts} wrap />}
      <ErrorText error={op.error} />
      <Unsaved />
    </div>
  );
  return (
    <>
      <TakenOutLine slug={slug} className="sticky top-0 z-30 flex flex-wrap items-center justify-between gap-x-4 gap-y-2 border-b border-line bg-surface px-4 py-2" />
      {leaving === null ? (
        <Grid
          // Another order is another page: it starts at its top.
          key={order}
          slug={slug}
          filter={{ person: personId, order }}
          // No select-all: the contract has no `assets/ids?person=` (a server that ignored the filter would select the library).
          scope={{ key: `person:${slug}:${personId}`, slug, writer, person: { id: personId, name: person.name } }}
          heading={heading}
          title={under}
          empty={t("faces.emptyPerson")}
          link={link}
        />
      ) : (
        <main>
          <Toolbar slug={slug} sized={false} onTop={noTop} heading={heading} />
          {under}
        </main>
      )}
      {dialog === "rename" ? <RenamePerson slug={slug} person={person} onClose={() => setDialog(null)} /> : null}
      {dialog === "merge" ? <MergePerson slug={slug} person={person} people={people.data} onClose={() => setDialog(null)} /> : null}
      {dialog === "link" ? <LinkMember slug={slug} person={person} onClose={() => setDialog(null)} /> : null}
      {dialog === "remove" ? (
        <RemovePerson slug={slug} person={person} onLeaving={(on) => setLeaving(on ? person : null)} onClose={() => setDialog(null)} />
      ) : null}
    </>
  );
}
