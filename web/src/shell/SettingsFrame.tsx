import { Link, type LinkProps } from "@tanstack/react-router";
import type { ReactNode } from "react";
import notices from "../generated/notices.txt?url";
import { useBackup, useFlagged, useSearchModel, useServerState, useSession } from "../api/queries";
import {
  BackIcon,
  circle,
  ClockIcon,
  Dot,
  DownloadIcon,
  DriveIcon,
  EyeIcon,
  PageBack,
  PersonIcon,
  PhoneIcon,
  PhotosIcon,
  SearchIcon,
  ServerIcon,
  WrenchIcon,
} from "../ui";
import { formatNumber, t } from "../i18n";
import { backupState } from "./BackupLine";
import { useCurrentLibrary } from "./useCurrentLibrary";

// A row as the photos' sidebar draws it (`SideNav`, which imports this file): 28 px, 44 for a finger.
const link =
  "group flex min-h-11 min-w-0 items-center gap-2 rounded-[7px] px-2 no-underline hover:bg-hover focus-visible:-outline-offset-2 aria-[current=page]:bg-pressed aria-[current=page]:font-semibold rail:pointer-fine:min-h-7";
const tile = "flex w-5 flex-none justify-center text-accent";
// The section is what is current, whichever library the address names.
const here = { includeSearch: false };

type Own = "account" | "devices" | "time-zones";
type Section = Own | "address" | "libraries" | "search" | "imports" | "last-import" | "backup" | "maintenance";

/** The sections of the administrators, in the order they are offered, each with its icon. */
const ADMINISTRATORS = [
  ["address", "shell.server", ServerIcon],
  ["libraries", "shell.libraries", PhotosIcon],
  ["search", "shell.search", SearchIcon],
  ["imports", "shell.watchedFolders", EyeIcon],
  ["last-import", "shell.fromService", DownloadIcon],
  ["backup", "shell.backup", DriveIcon],
  ["maintenance", "shell.maintenance", WrenchIcon],
] as const;

/** Whether this person may manage the server: an administrator, or anyone when login is off. */
export function useAdministrator(): boolean {
  const session = useSession().data;
  const account = session?.account;
  return account ? account.role === "administrator" : session?.no_login === true && !session.setup;
}

type State = { tone: "ok" | "attention" | "bad"; said: string } | null;

/** How Backup and Search stand, and whether the storage of the originals has a problem, for the dots beside their names: read only by an administrator. */
function useStates(administrator: boolean): Partial<Record<Section, State>> {
  const backup = useBackup({ enabled: administrator }).data;
  const search = useSearchModel({ enabled: administrator }).data;
  const originals = useServerState({ enabled: administrator }).data?.originals;
  const states: Partial<Record<Section, State>> = {};
  if (originals !== undefined && (originals.late || originals.trouble !== undefined || originals.damaged > 0)) {
    states.address = { tone: originals.away || originals.damaged > 0 ? "bad" : "attention", said: t("shell.storageFails") };
  }
  if (backup !== undefined) {
    const state = backupState(backup);
    states.backup =
      state.kind === "done"
        ? { tone: "ok", said: t("shell.backedUp") }
        : state.kind === "incomplete"
          ? { tone: "bad", said: t("shell.backupIncomplete") }
          : { tone: "attention", said: t(state.kind === "notYet" ? "shell.noBackupYet" : "shell.noBackup") };
  }
  if (search !== undefined && search.reason !== undefined) {
    states.search = search.ready ? { tone: "ok", said: t("shell.searchReady") } : { tone: "attention", said: t("shell.searchOff") };
  }
  return states;
}

const isOwn = (section: Section): section is Own => section === "account" || section === "devices" || section === "time-zones";

/** Where a section's row leads: a person's own are under `/settings`, the administrators' under `/admin`. */
function sectionLink(section: Section): LinkProps {
  if (isOwn(section)) return { to: "/settings/$section", params: { section }, activeOptions: here };
  if (section === "last-import") return { to: "/admin/imports/last", activeOptions: here };
  // The last import is a page under `imports` with a row of its own: only one of the two is current.
  return { to: "/admin/$section", params: { section }, activeOptions: section === "imports" ? { ...here, exact: true } : here };
}

function SectionLink({
  section,
  name,
  icon,
  state,
  children,
}: {
  section: Section;
  name: string;
  icon: ReactNode;
  state?: State | undefined;
  children?: ReactNode;
}) {
  const library = useCurrentLibrary();
  return (
    <li>
      <Link
        {...sectionLink(section)}
        search={{ library: library?.slug }}
        className={link}
        {...(state ? { "aria-description": state.said } : {})}
      >
        <span className={tile}>{icon}</span>
        <span className="min-w-0 flex-1 break-words">{name}</span>
        {children}
        {state ? <Dot tone={state.tone} /> : null}
      </Link>
    </li>
  );
}

/** The links to the settings sections that this person is offered, under "You" and "This server". */
export function SettingsLinks({ level = 2 }: { level?: 2 | 3 }) {
  const session = useSession().data;
  const library = useCurrentLibrary();
  const account = session?.account;
  const readable = library !== undefined && library.level !== "reader";
  const flagged = useFlagged(library?.slug ?? "", { enabled: readable });
  const flaggedTotal = (flagged.data?.months.reduce((sum, month) => sum + month.count, 0) ?? 0) + (flagged.data?.other ?? 0);
  const administrator = useAdministrator();
  const states = useStates(administrator);
  const Heading = level === 2 ? "h2" : "h3";
  const heading = "px-2 pt-4 pb-1 text-xs font-semibold text-muted first:pt-0";
  const yours = account !== undefined || (readable && flaggedTotal > 0);
  return (
    <div className="flex flex-col">
      {yours ? (
        <>
          <Heading className={heading}>{t("shell.you")}</Heading>
          <ul className="flex flex-col">
            {account ? (
              <>
                <SectionLink section="account" name={t("shell.yourAccount")} icon={<PersonIcon size={18} />} />
                <SectionLink section="devices" name={t("shell.devices")} icon={<PhoneIcon size={18} />} />
              </>
            ) : null}
            {readable && flaggedTotal > 0 ? (
              <SectionLink section="time-zones" name={t("shell.timeZones")} icon={<ClockIcon size={18} />}>
                {/* On the current row's ground muted text is too faint: the row's own ink. */}
                <span data-format className="text-xs font-normal text-muted group-aria-[current=page]:text-ink">
                  {formatNumber(flaggedTotal)}
                </span>
              </SectionLink>
            ) : null}
          </ul>
        </>
      ) : null}
      {administrator ? (
        <>
          <Heading className={heading}>{t("shell.thisServer")}</Heading>
          <ul className="flex flex-col">
            {ADMINISTRATORS.map(([section, name, Icon]) => (
              <SectionLink key={section} section={section} name={t(name)} icon={<Icon size={18} />} state={states[section]} />
            ))}
          </ul>
        </>
      ) : null}
    </div>
  );
}

/** The link to the licences of what the page is made of. */
export function NoticesLink() {
  return (
    <a href={notices} target="_blank" rel="noopener" className="flex min-h-11 items-center rounded-[7px] px-2 text-xs rail:pointer-fine:min-h-7 text-muted underline-offset-3 hover:text-ink hover:underline">
      {t("shell.notices")}
    </a>
  );
}

/** The sidebar of the settings: the way back to the photos, then the sections. */
export function SettingsNav() {
  const library = useCurrentLibrary();
  const row = "flex min-h-11 min-w-0 items-center gap-2 rounded-[7px] px-2 no-underline hover:bg-hover rail:pointer-fine:min-h-7";
  const back = (
    <>
      <span className="flex w-5 flex-none justify-center text-accent">
        <BackIcon size={16} />
      </span>
      <span className="min-w-0 break-words">{t("shell.photos")}</span>
    </>
  );
  return (
    <nav aria-label={t("shell.settings")} className="flex flex-col gap-4">
      {library ? (
        <Link to="/photos/$slug" params={{ slug: library.slug }} className={row}>
          {back}
        </Link>
      ) : (
        <Link to="/" className={row}>
          {back}
        </Link>
      )}
      <SettingsLinks />
      <NoticesLink />
    </nav>
  );
}

/** Where the way back leads on a phone, named by the place: More, the administrators' overview or the person's account. */
const BACK = {
  more: { link: { to: "/more" }, name: "shell.more" },
  overview: { link: { to: "/admin", search: (search) => search }, name: "shell.thisServer" },
  account: { link: { to: "/settings/$section", params: { section: "account" }, search: (search) => search }, name: "shell.yourAccount" },
} as const satisfies Record<string, { link: LinkProps; name: string }>;

/** Around a settings screen: on a phone, which has no sidebar, its toolbar leads back a level. */
export function SettingsFrame({ back, children }: { back: keyof typeof BACK; children: ReactNode }) {
  const { link, name } = BACK[back];
  return (
    <PageBack
      value={
        <Link {...link} aria-label={t(name)} title={t(name)} className={`${circle} rail:hidden`}>
          <BackIcon size={18} />
        </Link>
      }
    >
      {children}
    </PageBack>
  );
}
