import type { ReactNode } from "react";

/** The frame every icon shares: hidden from a screen reader, drawn in the current colour. */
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
    >
      {children}
    </svg>
  );
}

export function PhotosIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <rect x="3" y="4" width="14" height="12" rx="1.5" />
      <path d="M3 14l4-4 3 3 3-4 4 5" />
    </Icon>
  );
}

export function NoDateIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <rect x="3" y="4.5" width="14" height="12" rx="1.5" />
      <path d="M3 8h14M7 2.5v3M13 2.5v3M8 11l4 4M12 11l-4 4" />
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
    <Icon size={size}>
      <path d="M4 5.5h12M8 5.5V4h4v1.5M5.5 5.5l.6 10h7.8l.6-10M8.5 8.5v4.5M11.5 8.5v4.5" />
    </Icon>
  );
}

export function HeartIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <path d="M10 16.5S3.5 12.6 3.5 8A3.3 3.3 0 0110 6.6 3.3 3.3 0 0116.5 8c0 4.6-6.5 8.5-6.5 8.5z" />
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
    <Icon size={size}>
      <path d="M3.5 3.5h6l7 7-6 6-7-7zM7 7v.1" />
    </Icon>
  );
}

export function AlbumIcon({ size = 20 }: { size?: number }) {
  return (
    <Icon size={size}>
      <rect x="3" y="5.5" width="14" height="11" rx="1.5" />
      <path d="M5.5 3.5h9M3 13l4-3 3 2.5 3-2 4 3" />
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
    <Icon size={size}>
      <circle cx="10" cy="7" r="3.25" />
      <path d="M3.75 17c.6-3.2 3.1-5.25 6.25-5.25s5.65 2.05 6.25 5.25" />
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
