import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { useFaces, useLibraries, usePersons } from "../../api/queries";
import { FaceCrop } from "../../faces/FaceCrop";
import { t } from "../../i18n";

/** The persons of one library linked to the member; says how many it found once it knows. */
function InLibrary({ slug, name, memberId, found }: { slug: string; name: string; memberId: string; found(slug: string, count: number): void }) {
  const faces = useFaces(slug);
  const on = faces.data?.enabled === true;
  const people = usePersons(slug, { enabled: on });
  const rows = on ? people.data?.filter((one) => one.member?.member_id === memberId) : undefined;
  // Faces off or not for this account, and a people list that cannot be read, are none found; a read still going is not yet known.
  const count = rows !== undefined ? rows.length : faces.isPending || (on && people.isPending) ? undefined : 0;
  useEffect(() => {
    if (count !== undefined) found(slug, count);
  }, [slug, count, found]);
  return (
    <>
      {(rows ?? []).map((person) => (
        <div key={person.person_id} className="flex min-w-0 items-center gap-3">
          <FaceCrop face={person.cover} size={48} />
          <div className="min-w-0 flex-1">
            <p translate="no" className="break-words font-semibold">
              {person.name}
            </p>
            <p data-format className="break-words text-sm text-muted">
              {t("person.inLibrary", { library: name, count: person.faces })}
            </p>
          </div>
          <Link to="/people/$slug/$personId" params={{ slug, personId: person.person_id }} className="inline-flex min-h-11 items-center underline">
            {t("person.open")}
          </Link>
        </div>
      ))}
    </>
  );
}

/** Where a family member is in photos: each person linked to them, in each library the viewer reads that finds faces. */
export function InPhotos({ memberId }: { memberId: string }) {
  const libraries = useLibraries();
  const [counts, setCounts] = useState<Record<string, number>>({});
  const found = (slug: string, count: number) => setCounts((now) => (now[slug] === count ? now : { ...now, [slug]: count }));
  const list = libraries.data;
  if (list === undefined) return null;
  const known = list.every((library) => counts[library.slug] !== undefined);
  const none = known && list.every((library) => counts[library.slug] === 0);
  return (
    <div className="flex min-w-0 flex-col gap-3">
      {list.map((library) => (
        <InLibrary key={library.slug} slug={library.slug} name={library.name} memberId={memberId} found={found} />
      ))}
      {none ? <p className="text-muted">{t("person.notFound")}</p> : null}
    </div>
  );
}
