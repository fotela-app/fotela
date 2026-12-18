import { Link, useNavigate } from "@tanstack/react-router";
import { type ReactNode, useCallback, useState } from "react";
import { useFaces, useFamily, useOp, usePersons } from "../api/queries";
import type { NamedPerson } from "../api/shapes";
import { checkName } from "../faces/answers";
import { FaceCrop } from "../faces/FaceCrop";
import { LinkMember } from "../faces/LinkMember";
import { PersonPicker } from "../faces/PersonPicker";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { ErrorPage, LoadingPage, NotFound } from "../shell/states";
import { BackIcon, Button, CloseIcon, Dialog, DotsIcon, FamilyIcon, NextIcon, PencilIcon, PeopleIcon, TrashIcon } from "../ui";
import { TitleDialog } from "./Albums";
import { Grid } from "./collection/Grid";
import { CollectionFacts, CollectionHeading, headingAction, headingTool } from "./collection/Heading";
import { GUTTER } from "./timeline/layout";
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

/** The toolbar of a person being removed is told where the photos start: there are none to place. */
const noTop = () => {};

/**
 * One person: their face and name in the toolbar as the library has its dates, for a writer "Link to someone" while they
 * are linked to no one and a menu of Rename, Merge, the link and Remove; what is known of them under the toolbar (how
 * many photos, who they are in Family & friends); and their photos in a grid that can be selected in.
 */
export function Person({ slug, personId, writer }: { slug: string; personId: string; writer: boolean }) {
  const faces = useFaces(slug);
  const people = usePersons(slug, { enabled: faces.data?.enabled === true });
  const family = useFamily();
  const op = useOp(slug);
  // The person as it was when its removal was asked for: their photos are not read again until the people are shown.
  const [leaving, setLeaving] = useState<NamedPerson | null>(null);
  const [dialog, setDialog] = useState<"rename" | "merge" | "remove" | "link" | null>(null);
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
  const heading = (
    <CollectionHeading
      title={person.name}
      translate={false}
      back={
        <Link to="/people/$slug" params={{ slug }} aria-label={t("faces.backToPeople")} title={t("faces.backToPeople")} className={headingTool}>
          <BackIcon size={22} />
        </Link>
      }
      lead={<FaceCrop face={person.cover} size={36} />}
      actions={
        writer ? (
          <>
            {linked ? null : (
              // On a phone its icon alone, round as the menu's, so that the name keeps its room.
              <button
                type="button"
                onClick={() => setDialog("link")}
                title={t("faces.linkTo")}
                className={`${headingAction()} max-rail:w-11 max-rail:justify-center max-rail:rounded-full max-rail:bg-transparent max-rail:px-0`}
              >
                <FamilyIcon size={18} />
                <span className="max-rail:sr-only">{t("faces.linkTo")}</span>
              </button>
            )}
            <Menu label={t("faces.personMenu")} icon={<DotsIcon size={20} />} className={headingTool}>
              {(close) => (
                <>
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
          </>
        ) : undefined
      }
    />
  );
  const facts = (
    <div className={GUTTER}>
      <CollectionFacts facts={[t("faces.photos", { count: person.faces }), ...memberFacts(person, writer, family.data)]} />
      <ErrorText error={op.error} />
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
          heading={heading}
          title={facts}
          empty={t("faces.emptyPerson")}
          link={link}
        />
      ) : (
        <main>
          <Toolbar slug={slug} sized={false} gutter={GUTTER} onTop={noTop}>
            {heading}
          </Toolbar>
          {facts}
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
