import { useId, type ReactNode } from "react";

/** The frame every icon shares: hidden from a screen reader, drawn in the current colour, with round ends and corners. */
function Icon({
  size = 20,
  viewBox = "0 0 20 20",
  strokeWidth = 1.5,
  children,
}: {
  size?: number;
  viewBox?: string;
  strokeWidth?: number;
  children: ReactNode;
}) {
  return (
    <svg
      aria-hidden="true"
      width={size}
      height={size}
      viewBox={viewBox}
      fill="none"
      stroke="currentColor"
      strokeWidth={strokeWidth}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {children}
    </svg>
  );
}

/** The line icons of the mockup's sidebar are drawn on a 24 px grid. */
const LINE = { viewBox: "0 0 24 24", strokeWidth: 1.7 } as const;

const PETAL = "M5.7 11.6C5.7 8 8.8 5.7 13.4 5.7C16.2 5.7 18.3 7 18.3 9C18.3 11 16.6 12.3 14.2 12.3H6.4C6 12.3 5.7 12 5.7 11.6Z";
const PETALS = [
  ["#e49a80", "#d9734e"],
  ["#eac67d", "#e2b04a"],
  ["#a3c5ae", "#7fae8f"],
  ["#89a3c6", "#5b7fb0"],
] as const;

/** fotela's mark: four petals turned about the centre, each in its own colours (`src/icon/icon.svg` without its tile). */
export function Mark({ size = 24 }: { size?: number }) {
  const id = useId();
  return (
    <svg aria-hidden="true" width={size} height={size} viewBox="0 0 32 32">
      <defs>
        {PETALS.map(([from, to], index) => (
          <linearGradient key={index} id={`${id}${index}`} gradientUnits="userSpaceOnUse" x1="5" y1="5" x2="18" y2="12">
            <stop offset="0" stopColor={from} />
            <stop offset="1" stopColor={to} />
          </linearGradient>
        ))}
      </defs>
      {PETALS.map((_, index) => (
        <path key={index} d={PETAL} fill={`url(#${id}${index})`} transform={`rotate(${index * 90} 16 16)`} />
      ))}
    </svg>
  );
}

export function PhotosIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="3" y="4.5" width="18" height="15" rx="2.5" />
      <circle cx="8.6" cy="10" r="1.4" />
      <path d="m3.8 17.4 4.3-4.1a2 2 0 0 1 2.7-.1l3.2 2.9M14.2 15.6l1.9-1.7a2 2 0 0 1 2.7 0l2 1.8" />
    </Icon>
  );
}

export function NoDateIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="3.5" y="5" width="17" height="15.5" rx="2.2" />
      <path d="M8 2.8v4.4M16 2.8v4.4M3.5 10h17M5.2 19.6 18.8 6.2" />
    </Icon>
  );
}

export function MoreIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M4 5h12M4 10h12M4 15h12" />
    </Icon>
  );
}

/** Three dots in a row: more actions. */
export function DotsIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="5.2" cy="12" r="1.5" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1.5" fill="currentColor" stroke="none" />
      <circle cx="18.8" cy="12" r="1.5" fill="currentColor" stroke="none" />
    </Icon>
  );
}

/** A star of a rating: an outline, or `filled`. */
export function StarIcon({ size = 20, filled = false }: { size?: number; filled?: boolean }) {
  return (
    <Icon size={size} viewBox="0 0 24 24" strokeWidth={1.5}>
      <path d="m12 3.6 2.6 5.4 5.9.8-4.3 4.1 1 5.9-5.2-2.9-5.2 2.9 1-5.9-4.3-4.1 5.9-.8Z" fill={filled ? "currentColor" : "none"} />
    </Icon>
  );
}

export function FileIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M6.4 3.6h7.2l4 4v12.8H6.4ZM13.4 3.6v4.2h4.2" />
    </Icon>
  );
}

export function FolderIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M3.5 7.5a2 2 0 0 1 2-2h3.8l2 2h7.2a2 2 0 0 1 2 2v7.5a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" />
    </Icon>
  );
}

export function LaterIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.5V12l3 2" />
    </Icon>
  );
}

export function BackIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M12 4l-6 6 6 6" />
    </Icon>
  );
}

export function NextIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M8 4l6 6-6 6" />
    </Icon>
  );
}

export function CloseIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M5 5l10 10M15 5L5 15" />
    </Icon>
  );
}

export function CheckIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} viewBox="0 0 16 16" strokeWidth={2}>
      <path d="M3 8.5l3.5 3.5L13 5" />
    </Icon>
  );
}

/** Work under way: an arc that turns (`animate-spin`), still when the system asks for less motion. */
export function BusyIcon({ size = 20 }: { size?: number }) {
  return (
    <span data-busy className="inline-flex animate-spin motion-reduce:animate-none">
      <Icon size={size} strokeWidth={2}>
        <circle cx="10" cy="10" r="7" opacity="0.25" />
        <path d="M10 3a7 7 0 0 1 7 7" strokeLinecap="round" />
      </Icon>
    </span>
  );
}

export function DownloadIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M10 3v10M6 9.5l4 4 4-4M4 17h12" />
    </Icon>
  );
}

export function UploadIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M10 13V3M6 6.5l4-4 4 4M4 13v3.5h12V13" />
    </Icon>
  );
}

export function DetailsIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <circle cx="10" cy="10" r="7" />
      <path d="M10 9.2v4.4M10 6.4v.2" />
    </Icon>
  );
}

export function ChevronDownIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} viewBox="0 0 12 12">
      <path d="M3 4.5l3 3 3-3" />
    </Icon>
  );
}

export function PlayIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M7 5l8 5-8 5z" />
    </Icon>
  );
}

export function TrashIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M4 7h16M9.6 7V4.9a1.4 1.4 0 0 1 1.4-1.4h2a1.4 1.4 0 0 1 1.4 1.4V7M6.2 7 7 19.2a1.9 1.9 0 0 0 1.9 1.8h6.2a1.9 1.9 0 0 0 1.9-1.8L17.8 7M10.2 11v6M13.8 11v6" />
    </Icon>
  );
}

/** `filled`: the heart of a favourite, filled with the current colour. */
export function HeartIcon({ size = 20, filled = false }: { size?: number; filled?: boolean }) {
  return (
    <Icon size={size} {...LINE}>
      <path
        d="M20.8 5.9a5 5 0 0 0-7.1 0L12 7.6l-1.7-1.7a5 5 0 1 0-7.1 7.1L12 21.7l8.8-8.7a5 5 0 0 0 0-7.1Z"
        fill={filled ? "currentColor" : "none"}
      />
    </Icon>
  );
}

/** Three dots in a row: more actions, in a menu. */
export function EllipsisIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="5.2" cy="12" r="1.5" fill="currentColor" stroke="none" />
      <circle cx="12" cy="12" r="1.5" fill="currentColor" stroke="none" />
      <circle cx="18.8" cy="12" r="1.5" fill="currentColor" stroke="none" />
    </Icon>
  );
}

/** A Live Photo: a dot, a ring around it, and a dotted ring outside (drawn here, in the manner of the phone's mark). */
/** With `label` it is a picture named for a screen reader (a tile's mark), else hidden like the other icons. */
export function LivePhotoIcon({ size = 20, label, className }: { size?: number; label?: string; className?: string }) {
  return (
    <svg
      {...(label === undefined ? { "aria-hidden": true } : { role: "img", "aria-label": label })}
      width={size}
      height={size}
      viewBox="0 0 20 20"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.5}
      className={className}
    >
      <circle cx="10" cy="10" r="1.75" fill="currentColor" stroke="none" />
      <circle cx="10" cy="10" r="4.5" />
      <circle cx="10" cy="10" r="8" strokeLinecap="round" strokeDasharray="0 2.513" strokeWidth={1.75} />
    </svg>
  );
}

export function TagIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M4 11.6V6a2 2 0 0 1 2-2h5.6a2 2 0 0 1 1.4.6l7 7a2 2 0 0 1 0 2.8l-5.6 5.6a2 2 0 0 1-2.8 0l-7-7a2 2 0 0 1-.6-1.4Z" />
      <circle cx="8.4" cy="8.4" r="1.3" />
    </Icon>
  );
}

export function AlbumIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="3.5" y="6.5" width="17" height="13.5" rx="2.2" />
      <circle cx="9" cy="12" r="1.4" />
      <path d="M7.5 3.5h9M3.9 18.4l4.1-3.7a2 2 0 0 1 2.6 0l2.9 2.6M13.4 16.1l1.7-1.5a2 2 0 0 1 2.6 0l2.4 2" />
    </Icon>
  );
}

/** Albums shared with this account: a person and an arrow. */
export function SharedIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="9.4" cy="8.4" r="3.1" />
      <path d="M3.8 19.6a5.6 5.6 0 0 1 11.2 0M16.6 11.4h5M19.2 8.8l2.6 2.6-2.6 2.6" />
    </Icon>
  );
}

export function AddIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M10 4v12M4 10h12" />
    </Icon>
  );
}

export function PeopleIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="9" cy="8.2" r="3.1" />
      <path d="M3.4 19.4a5.6 5.6 0 0 1 11.2 0M16 5.6a3 3 0 0 1 0 5.9M17.6 14.4a5.6 5.6 0 0 1 3 5" />
    </Icon>
  );
}

export function FamilyIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="7.6" cy="7.6" r="2.7" />
      <circle cx="16.6" cy="8.4" r="2.2" />
      <path d="M2.8 19.6a4.9 4.9 0 0 1 9.7 0M14 19.6a4 4 0 0 1 7.4-2" />
      <circle cx="12.3" cy="14.4" r="1.5" />
    </Icon>
  );
}

export function FaceBoxIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M3 7V4.5A1.5 1.5 0 0 1 4.5 3H7M13 3h2.5A1.5 1.5 0 0 1 17 4.5V7M17 13v2.5a1.5 1.5 0 0 1-1.5 1.5H13M7 17H4.5A1.5 1.5 0 0 1 3 15.5V13" />
      <circle cx="10" cy="8.5" r="2.25" />
      <path d="M6.5 14c.6-1.7 1.9-2.6 3.5-2.6s2.9.9 3.5 2.6" />
    </Icon>
  );
}

export function DriveIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M3.5 13.5 6 6.2a2 2 0 0 1 1.9-1.4h8.2A2 2 0 0 1 18 6.2l2.5 7.3" />
      <rect x="3.5" y="13.5" width="17" height="6" rx="2" />
      <path d="M7.2 16.5h.1M10.4 16.5h.1" />
    </Icon>
  );
}

export function CloudIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M7.5 18.5a4 4 0 0 1-.5-8 5.2 5.2 0 0 1 10-.6 4.3 4.3 0 0 1-.5 8.6Z" />
    </Icon>
  );
}

export function LockIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="5" y="10.5" width="14" height="9.5" rx="2" />
      <path d="M8.2 10.5V7.8a3.8 3.8 0 0 1 7.6 0v2.7" />
    </Icon>
  );
}

/** Something went wrong: an exclamation mark in a triangle. */
export function AlertIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M10.3 4.9 3.2 17.2a2 2 0 0 0 1.7 3h14.2a2 2 0 0 0 1.7-3L13.7 4.9a2 2 0 0 0-3.4 0ZM12 9.5v4.2M12 16.8v.1" />
    </Icon>
  );
}

export function SearchIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <circle cx="8.75" cy="8.75" r="5.25" />
      <path d="M12.6 12.6l4.4 4.4" />
    </Icon>
  );
}

/** Administration: two stacked units of a rack. */
export function ServerIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="4" y="4" width="16" height="7" rx="2" />
      <rect x="4" y="13" width="16" height="7" rx="2" />
      <path d="M7.5 7.5h.1M7.5 16.5h.1" />
    </Icon>
  );
}

/** One person: the account settings. */
export function PersonIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="12" cy="8.5" r="3.6" />
      <path d="M5 19.8a7 7 0 0 1 14 0" />
    </Icon>
  );
}

export function PhoneIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="7" y="3" width="10" height="18" rx="2.4" />
      <path d="M11 18h2" />
    </Icon>
  );
}

/** Watched folders. */
export function EyeIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M2.8 12s3.4-6.2 9.2-6.2 9.2 6.2 9.2 6.2-3.4 6.2-9.2 6.2S2.8 12 2.8 12Z" />
      <circle cx="12" cy="12" r="2.6" />
    </Icon>
  );
}

/** Maintenance. */
export function WrenchIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M14.6 6.1a4.2 4.2 0 0 0 5.3 5.3l-8.1 8.1a2.2 2.2 0 0 1-3.1-3.1l8.1-8.1a4.2 4.2 0 0 1-2.2-2.2Z" />
    </Icon>
  );
}

/** An address on a network. */
export function GlobeIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M3.5 12h17M12 3.5c2.4 2.5 3.4 5.3 3.4 8.5s-1 6-3.4 8.5c-2.4-2.5-3.4-5.3-3.4-8.5s1-6 3.4-8.5Z" />
    </Icon>
  );
}

/** A password, a login. */
export function KeyIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="8" cy="12" r="3.8" />
      <path d="M11.8 12H21M17.5 12v3.2M20.5 12v2.2" />
    </Icon>
  );
}

export function ProcessorIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="6.5" y="6.5" width="11" height="11" rx="2" />
      <path d="M9.5 3.5v3M14.5 3.5v3M9.5 17.5v3M14.5 17.5v3M3.5 9.5h3M3.5 14.5h3M17.5 9.5h3M17.5 14.5h3" />
    </Icon>
  );
}

export function MemoryIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="3.5" y="7" width="17" height="10" rx="1.8" />
      <path d="M7.5 7v10M12 7v10M16.5 7v10M5.5 17v2.5M18.5 17v2.5" />
    </Icon>
  );
}

/** A program that came with fotela, or a model to download. */
export function PackageIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M12 3.5 20 7.6v8.8L12 20.5 4 16.4V7.6Z" />
      <path d="M4 7.6 12 12l8-4.4M12 12v8.5" />
    </Icon>
  );
}

export function PencilIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M4.5 19.5l1-4.2L15.8 5a2 2 0 0 1 2.9 0l.3.3a2 2 0 0 1 0 2.9L8.7 18.5Z" />
    </Icon>
  );
}

export function LogOutIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M14 4.5h3.5a2 2 0 0 1 2 2v11a2 2 0 0 1-2 2H14M10 16l-4-4 4-4M6 12h9" />
    </Icon>
  );
}

/** Reading again: a scan, a model looking at photos. */
export function RefreshIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M19.5 12a7.5 7.5 0 1 1-2.2-5.3M19.5 4.5v4h-4" />
    </Icon>
  );
}

/** Checked and found whole: Maintenance's verify. */
export function ShieldIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M12 3.5 19 6v5.5c0 4.3-2.9 7.6-7 9-4.1-1.4-7-4.7-7-9V6Z" />
      <path d="m9 12 2.2 2.2L15.2 10" />
    </Icon>
  );
}

export function LaptopIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="5" y="5" width="14" height="10" rx="1.6" />
      <path d="M3 18.5h18" />
    </Icon>
  );
}

/** Where fotela's time zones are chosen. */
export function ClockIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.5V12l3 2" />
    </Icon>
  );
}

/** A place on a map. */
export function PinIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M12 21s6.5-6 6.5-11a6.5 6.5 0 0 0-13 0c0 5 6.5 11 6.5 11Z" />
      <circle cx="12" cy="10" r="2.3" />
    </Icon>
  );
}

/** A description: lines of text. */
export function TextIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <path d="M5 6.5h14M5 11.5h14M5 16.5h8" />
    </Icon>
  );
}

/** Copies: two sheets, one over the other. */
export function CopyIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="8.5" y="8.5" width="11" height="11" rx="2" />
      <path d="M15.5 8.5v-2a2 2 0 0 0-2-2h-7a2 2 0 0 0-2 2v7a2 2 0 0 0 2 2h2" />
    </Icon>
  );
}

/** Stopped: a square. */
export function StopIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="6.5" y="6.5" width="11" height="11" rx="2" />
    </Icon>
  );
}

/** The window with its sidebar: shows and hides it. */
export function SidebarIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="3" y="4.5" width="18" height="15" rx="3.2" />
      <path d="M9.3 4.5v15M5.7 8.2h1.2M5.7 11h1.2" />
    </Icon>
  );
}

/** Beside a name that is one of a few: a press offers the others. */
export function UpDownIcon({ size = 12 }: { size?: number }) {
  return (
    <Icon size={size} viewBox="0 0 12 12" strokeWidth={1.4}>
      <path d="M3.5 4.7 6 2.2l2.5 2.5M3.5 7.3 6 9.8l2.5-2.5" />
    </Icon>
  );
}

export function MinusIcon({ size = 12 }: { size?: number }) {
  return (
    <Icon size={size} viewBox="0 0 12 12" strokeWidth={1.4}>
      <path d="M2.5 6h7" />
    </Icon>
  );
}

export function PlusIcon({ size = 12 }: { size?: number }) {
  return (
    <Icon size={size} viewBox="0 0 12 12" strokeWidth={1.4}>
      <path d="M2.5 6h7M6 2.5v7" />
    </Icon>
  );
}

/** Two alike, one behind the other. */
export function DuplicatesIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} {...LINE}>
      <rect x="3.2" y="7.6" width="13.2" height="13.2" rx="2.6" />
      <path d="M7.6 4.6a2.6 2.6 0 0 1 1.6-1.4h9a2.6 2.6 0 0 1 2.6 2.6v9a2.6 2.6 0 0 1-1.4 1.6" />
    </Icon>
  );
}

/** To see it large: arrows to two corners. */
export function ExpandIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size} viewBox="0 0 24 24" strokeWidth={1.8}>
      <path d="M14 4h6v6M20 4l-7 7M10 20H4v-6M4 20l7-7" />
    </Icon>
  );
}
