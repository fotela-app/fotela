// The part of the account settings about one's own member: the picture, from one's own faces, and who may rename one in photos.
import { useEffect, useState } from "react";
import { useAsset, useChangeMember, useCollection, useFamily, useLibraries, useOwnMember, useSession } from "../../api/queries";
import type { Library, NamedPerson } from "../../api/shapes";
import { faceKey } from "../../faces/answers";
import { FaceCrop } from "../../faces/FaceCrop";
import { t } from "../../i18n";
import { ErrorText } from "../../shell/ErrorText";
import { Button, Group, PencilIcon, Row, Rows, Segmented } from "../../ui";
import { Avatar } from "../family/Avatar";
import { PeopleSource, useReports, WhoIsMe } from "../who/WhoIsMe";

type Source = { library: Library; person: NamedPerson };
type Chosen = { asset: string; box: number[] };

const faceButton = "flex size-14 cursor-pointer items-center justify-center rounded-full border-0 bg-transparent p-0 hover:bg-hover";

function FaceChoice({ person, face, disabled, onChoose }: { person: NamedPerson; face: Chosen; disabled: boolean; onChoose(face: Chosen): void }) {
  return (
    <li>
      <button type="button" disabled={disabled} aria-label={t("account.useFace", { name: person.name })} onClick={() => onChoose(face)} className={faceButton}>
        <FaceCrop face={face} size={48} />
      </button>
    </li>
  );
}

/** The faces of one photo that are this person's. */
function FacesOfPhoto({ person, id, skip, disabled, onChoose }: { person: NamedPerson; id: string; skip: string | undefined; disabled: boolean; onChoose(face: Chosen): void }) {
  const asset = useAsset(id);
  return (
    <>
      {(asset.data?.faces ?? [])
        .filter((face) => face.person_id === person.person_id)
        .map((face) => ({ asset: id, box: face.box }))
        .filter((face) => faceKey(face) !== skip)
        .map((face) => (
          <FaceChoice key={faceKey(face)} person={person} face={face} disabled={disabled} onChoose={onChoose} />
        ))}
    </>
  );
}

/** A person's cover and the faces of its first 12 photos. */
function FacesOf({ pick, disabled, onChoose }: { pick: Source; disabled: boolean; onChoose(face: Chosen): void }) {
  const { library, person } = pick;
  const photos = useCollection(library.slug, { person: person.person_id });
  const ids = (photos.data?.pages[0]?.items ?? []).slice(0, 12).map((item) => item.id);
  const cover = person.cover === undefined ? undefined : { asset: person.cover.asset, box: person.cover.box };
  return (
    <>
      {cover !== undefined ? <FaceChoice person={person} face={cover} disabled={disabled} onChoose={onChoose} /> : null}
      {ids.map((id) => (
        <FacesOfPhoto key={id} person={person} id={id} skip={cover === undefined ? undefined : faceKey(cover)} disabled={disabled} onChoose={onChoose} />
      ))}
    </>
  );
}

function Picture({ me, name, hasPicture }: { me: string | undefined; name: string; hasPicture: boolean }) {
  const libraries = useLibraries();
  const change = useChangeMember();
  const [reports, report] = useReports();
  const [open, setOpen] = useState(false);
  const [asking, setAsking] = useState(false);
  const list = libraries.data ?? [];
  const known = libraries.data !== undefined && list.every((library) => reports[library.slug] !== undefined);
  const picks: Source[] = list.flatMap((library) =>
    (reports[library.slug] ?? []).filter((person) => me !== undefined && person.member?.member_id === me).map((person) => ({ library, person })),
  );
  async function choose(pick: Source | undefined, face: Chosen | null) {
    if (me === undefined) return;
    try {
      await change.mutateAsync({ id: me, picture: face === null || pick === undefined ? null : { library_id: pick.library.library_id, asset_id: face.asset, box: face.box } });
    } catch {
      return; // the error shows under the picture
    }
    setOpen(false);
  }
  return (
    <>
      {list.map((library) => (
        <PeopleSource key={library.slug} library={library} report={report} />
      ))}
      <Row
        icon={<Avatar name={name} memberId={me} picture={hasPicture} size={40} />}
        label={hasPicture ? t("account.picture") : known && picks.length === 0 ? t("account.notLinked") : t("account.picture")}
        hint={known && picks.length === 0 ? t("account.linkHint") : undefined}
      >
        {known && picks.length > 0 ? (
          <Button onClick={() => setOpen(!open)} aria-expanded={open}>
            {hasPicture ? t("account.chooseAnother") : t("account.choosePicture")}
          </Button>
        ) : null}
        {hasPicture ? <Button onClick={() => void choose(undefined, null)}>{t("account.removePicture")}</Button> : null}
        {known && picks.length === 0 && !asking ? <Button onClick={() => setAsking(true)}>{t("who.title")}</Button> : null}
      </Row>
      {open ? (
        <Row>
          <ul className="m-0 flex list-none flex-wrap gap-2 p-0">
            {picks.map((pick) => (
              <FacesOf key={`${pick.library.slug}/${pick.person.person_id}`} pick={pick} disabled={change.isPending} onChoose={(face) => void choose(pick, face)} />
            ))}
          </ul>
        </Row>
      ) : null}
      {asking ? (
        <Row>
          <div className="min-w-0 flex-1">
            <WhoIsMe onDone={() => setAsking(false)} />
          </div>
        </Row>
      ) : null}
      {change.error ? (
        <Row>
          <ErrorText error={change.error} />
        </Row>
      ) : null}
    </>
  );
}

export function YouInPhotos() {
  const account = useSession().data?.account;
  const family = useFamily();
  const own = useOwnMember();
  const change = useChangeMember();
  const [saved, setSaved] = useState(false);
  useEffect(() => {
    if (!saved) return;
    const timer = setTimeout(() => setSaved(false), 3000);
    return () => clearTimeout(timer);
  }, [saved]);
  if (!account) return null;
  const me = family.data?.me;
  const member = family.data?.members.find((one) => one.member_id === me);
  async function say(rename_self: boolean) {
    setSaved(false);
    try {
      const id = me ?? (await own.mutateAsync())?.me;
      if (id === undefined) return;
      await change.mutateAsync({ id, rename_self });
      setSaved(true);
    } catch {
      return; // the error shows under the choice
    }
  }
  return (
    <Group title={t("account.youInPhotos")} foot={<output className="empty:sr-only">{saved ? t("account.nameSaved") : ""}</output>}>
      <Rows>
        <Picture me={me} name={member?.name ?? account.name} hasPicture={member?.has_picture === true} />
        <Row icon={<PencilIcon />} label={t("account.whoRenames")} hint={t("account.renameHint")}>
          <Segmented
            label={t("account.whoRenames")}
            // Without a member of one's own, anyone may rename the persons said to be one: the server's default.
            value={member?.rename_self === true ? "me" : "anyone"}
            options={[
              { value: "me", label: t("account.onlyMe") },
              { value: "anyone", label: t("account.anyone") },
            ]}
            disabled={change.isPending || own.isPending}
            onChange={(value) => void say(value === "me")}
          />
        </Row>
        {change.error ?? own.error ? (
          <Row>
            <ErrorText error={change.error ?? own.error} />
          </Row>
        ) : null}
      </Rows>
    </Group>
  );
}
