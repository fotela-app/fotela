// The parts every page of the settings and of administration is made of (design: mockups/macos-photos): a status card that says
// where things stand, then groups of rows, an explanation only where it is needed, and the longer
// ones folded away.
import { type ReactNode, useId } from "react";
import { ChevronDownIcon } from "./icons";
import { PageBar } from "./PageBar";

/**
 * A `<progress>` in the theme's colours: the browser's own takes its colours from the system. Without
 * a value only the track shows. Add a width (`w-full`, `w-36`).
 */
export const progressBar =
  "block h-1.5 appearance-none overflow-hidden rounded-full border-0 bg-line [&::-webkit-progress-bar]:bg-line [&::-webkit-progress-value]:bg-accent [&::-moz-progress-bar]:bg-accent [&:indeterminate::-moz-progress-bar]:bg-transparent";

/** How something stands: fine, worth a look, wrong, at work, or neither. */
export type Tone = "ok" | "attention" | "bad" | "busy" | "neutral";

/** The colour of the icon that says how something stands. */
const INK: Record<Tone, string> = {
  ok: "text-good",
  attention: "text-attention",
  bad: "text-danger",
  busy: "text-accent",
  neutral: "text-muted",
};

/** A page of the settings or of administration: its title, then its parts, all at the same measure. */
export function SettingsPage({
  title,
  translate,
  children,
  headingRef,
  actions,
  back,
}: {
  title: string;
  /** False for a name a person gave, which the browser is not to translate. */
  translate?: boolean;
  children?: ReactNode;
  headingRef?: React.Ref<HTMLHeadingElement>;
  /** The page's own button in its toolbar. */
  actions?: ReactNode;
  /** The way back of a page under another, in place of the frame's. */
  back?: ReactNode;
}) {
  const heading = {
    title,
    ...(translate === undefined ? {} : { translate }),
    ...(headingRef === undefined ? {} : { headingRef }),
    ...(actions === undefined ? {} : { actions }),
    ...(back === undefined ? {} : { back }),
  };
  return (
    <main>
      <PageBar heading={heading} />
      <div className="mx-auto flex w-full max-w-172 min-w-0 flex-col gap-5.5 px-3.5 pt-2 pb-10 rail:px-6">{children}</div>
    </main>
  );
}

/**
 * Where a section stands, first: an icon in its tone, a heading that names the state, a line more,
 * and what to do about it, with no box round them. `picture` takes the icon's place (a person's picture).
 */
export function StatusCard({
  tone,
  icon,
  picture,
  title,
  detail,
  action,
  children,
  label,
}: {
  tone: Tone;
  icon?: ReactNode;
  picture?: ReactNode;
  title: ReactNode;
  detail?: ReactNode;
  action?: ReactNode;
  children?: ReactNode;
  label?: string;
}) {
  return (
    <section aria-label={label} className="flex min-w-0 flex-col gap-4 px-0.5 py-1">
      <div className="flex min-w-0 flex-wrap items-center gap-3.5">
        <div className="flex min-w-0 flex-[1_1_18rem] items-center gap-3.5">
          {picture ?? (icon === undefined ? null : <span className={`flex flex-none self-start pt-px ${INK[tone]}`}>{icon}</span>)}
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            <h2 className="text-2xl leading-tight font-bold tracking-[-0.015em] text-balance">{title}</h2>
            {detail === undefined || detail === null ? null : <div className="max-w-[62ch] min-w-0 break-words text-muted">{detail}</div>}
          </div>
        </div>
        {action === undefined || action === null ? null : <div className="flex w-full flex-wrap gap-2 [&>*]:grow rail:w-auto rail:[&>*]:grow-0">{action}</div>}
      </div>
      {children}
    </section>
  );
}

/**
 * A group of rows under a heading, with an action beside the heading (Change…) and a line
 * beneath the rows when one is needed. Without a title, `label` names the group.
 */
export function Group({
  title,
  label,
  action,
  foot,
  children,
}: {
  title?: string;
  label?: string;
  action?: ReactNode;
  foot?: ReactNode;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <section aria-labelledby={title === undefined ? undefined : id} aria-label={title === undefined ? label : undefined} className="flex min-w-0 flex-col gap-1.5">
      {title === undefined && action === undefined ? null : (
        <div className="flex min-h-7 min-w-0 flex-wrap items-center justify-between gap-x-3 px-1">
          {title === undefined ? <span /> : <h2 id={id}>{title}</h2>}
          {action}
        </div>
      )}
      {children}
      {foot === undefined || foot === null ? null : <div className="max-w-[68ch] px-1 text-xs text-muted">{foot}</div>}
    </section>
  );
}

/** The line between two rows starts where their text does, as the system's lists draw it.
 * In a dialog, whose own ground is near a group's in the dark, they are the field's shade. */
const ROWS =
  "min-w-0 overflow-hidden rounded-[11px] bg-group [dialog_&]:bg-field [&>*]:relative [&>*+*]:before:pointer-events-none [&>*+*]:before:absolute [&>*+*]:before:inset-x-3.5 [&>*+*]:before:top-0 [&>*+*]:before:h-px [&>*+*]:before:bg-line";

/** The rounded box rows sit in, a line between each two. With `list`, a list whose items are its rows. */
export function Rows({ children, label, list = false }: { children: ReactNode; label?: string; list?: boolean }) {
  if (list)
    return (
      <ul aria-label={label} className={ROWS}>
        {children}
      </ul>
    );
  return (
    <div aria-label={label} role={label === undefined ? undefined : "group"} className={ROWS}>
      {children}
    </div>
  );
}

/**
 * One row: an icon, what it is (with a line more beneath), and its value or control at the end.
 * `head` makes it the first row of a thing (a library, a folder): its name stands out.
 */
export function Row({
  icon,
  label,
  hint,
  children,
  head = false,
  tone,
  labelId,
}: {
  icon?: ReactNode;
  label?: ReactNode;
  hint?: ReactNode;
  children?: ReactNode;
  head?: boolean;
  /** Colours the icon alone: the row's words say what is wrong. */
  tone?: "ok" | "attention" | "bad";
  labelId?: string;
}) {
  return (
    <div className={`flex min-h-12 min-w-0 flex-wrap items-center gap-x-3 gap-y-2 px-3.5 rail:pointer-fine:min-h-10.5 ${head ? "py-3" : "py-1.75"}`}>
      {icon === undefined ? null : <span className={`flex flex-none ${INK[tone ?? "neutral"]}`}>{icon}</span>}
      {label === undefined ? null : (
        <div className="flex min-w-0 flex-[1_1_12rem] flex-col gap-0.5">
          <span id={labelId} className={`min-w-0 break-words ${head ? "font-semibold" : ""}`}>
            {label}
          </span>
          {hint === undefined || hint === null ? null : <span className="text-xs text-muted">{hint}</span>}
        </div>
      )}
      {children === undefined || children === null ? null : (
        <div className={`flex min-w-0 flex-wrap items-center gap-2 ${label === undefined ? "flex-1" : "flex-[1_1_auto] justify-end text-right"}`}>
          {children}
        </div>
      )}
    </div>
  );
}

/** The look of a row that is itself a link, a button or a label: the whole of it answers. */
export const rowLook =
  "flex w-full min-h-12 min-w-0 items-center gap-3 px-3.5 py-1.75 text-left no-underline hover:bg-hover focus-visible:-outline-offset-2 rail:pointer-fine:min-h-10.5";

/**
 * A row that is one of a few choices: put them in one `<Rows>` inside a `role="radiogroup"`. The radio
 * button is named by the label alone; the hint describes it.
 */
export function RadioRow({
  name,
  value,
  checked,
  onChange,
  label,
  hint,
  end,
  disabled = false,
}: {
  name: string;
  value: string;
  checked: boolean;
  onChange: () => void;
  label: ReactNode;
  hint?: ReactNode;
  end?: ReactNode;
  disabled?: boolean;
}) {
  const labelId = useId();
  const hintId = useId();
  const hinted = hint !== undefined && hint !== null;
  return (
    <label className={rowLook}>
      <input
        type="radio"
        name={name}
        value={value}
        checked={checked}
        disabled={disabled}
        onChange={onChange}
        aria-labelledby={labelId}
        aria-describedby={hinted ? hintId : undefined}
        className="m-0 size-4 flex-none accent-accent"
      />
      <span className="flex min-w-0 flex-[1_1_8rem] flex-col gap-0.5">
        <span id={labelId} className="min-w-0 break-words">
          {label}
        </span>
        {hinted ? (
          <span id={hintId} className="text-xs text-muted">
            {hint}
          </span>
        ) : null}
      </span>
      {end === undefined || end === null ? null : <span className="min-w-0 break-words text-right text-muted">{end}</span>}
    </label>
  );
}

const PILL: Record<Tone, string> = {
  ok: "bg-tint text-tint-ink",
  attention: "bg-warn text-warn-ink",
  bad: "bg-danger/10 text-danger",
  busy: "bg-tint text-tint-ink",
  neutral: "bg-field text-muted",
};

/** A short state beside a value: Included, On, Not installed. */
export function Pill({ tone = "neutral", children }: { tone?: Tone; children: ReactNode }) {
  return <span className={`inline-flex items-center rounded-full px-2 py-0.5 text-xs whitespace-nowrap ${PILL[tone]}`}>{children}</span>;
}

/** A dot of colour: fine, worth a look, or wrong. It only repeats what is said beside it, or in its link's description. */
export function Dot({ tone }: { tone: "ok" | "attention" | "bad" }) {
  const colour = tone === "ok" ? "bg-good" : tone === "attention" ? "bg-attention" : "bg-danger";
  return <span aria-hidden="true" className={`inline-block size-2 flex-none rounded-full ${colour}`} />;
}

/** One of a few choices, side by side: radio buttons drawn as a segmented control. */
export function Segmented<V extends string>({
  label,
  value,
  options,
  onChange,
  disabled = false,
  describedBy,
  uneven = false,
}: {
  label: string;
  describedBy?: string | undefined;
  /** On a phone each is as wide as its words, where equal parts would break a long one. */
  uneven?: boolean;
  value: V | undefined;
  options: readonly { value: V; label: string; disabled?: boolean }[];
  onChange: (value: V) => void;
  disabled?: boolean;
}) {
  const name = useId();
  return (
    <div role="radiogroup" aria-label={label} aria-describedby={describedBy} className="flex w-full max-w-full gap-0.5 rounded-full bg-field p-0.5 rail:inline-flex rail:w-auto">
      {options.map((option) => (
        <label key={option.value} className={`relative flex min-w-0 rail:flex-initial ${uneven ? "flex-auto" : "flex-1"}`}>
          <input
            type="radio"
            name={name}
            value={option.value}
            checked={value === option.value}
            disabled={disabled || option.disabled === true}
            onChange={() => onChange(option.value)}
            className="peer absolute inset-0 m-0 cursor-pointer appearance-none bg-transparent outline-none disabled:cursor-default"
          />
          <span
            className={`pointer-events-none flex min-h-11 w-full items-center justify-center rounded-full py-0.5 text-center text-base [overflow-wrap:anywhere] rail:px-3 rail:pointer-fine:min-h-6 text-muted in-[.glass]:text-ink peer-checked:bg-raised peer-checked:font-semibold peer-checked:text-ink peer-checked:shadow-raised peer-focus-visible:outline-2 peer-focus-visible:outline-offset-1 peer-focus-visible:outline-accent peer-disabled:opacity-45 ${uneven ? "px-1.5" : "px-3"}`}
          >
            {option.label}
          </span>
        </label>
      ))}
    </div>
  );
}

/** On or off, and nothing else: a checkbox drawn as a switch. */
export function Switch({
  label,
  checked,
  onChange,
  disabled = false,
  describedBy,
}: {
  label: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  describedBy?: string;
}) {
  return (
    <span className="relative inline-flex h-5.5 w-9.5 flex-none">
      <input
        type="checkbox"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        aria-describedby={describedBy}
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
        className="peer absolute -inset-x-1 -inset-y-2.75 m-0 cursor-pointer appearance-none bg-transparent outline-none disabled:cursor-default"
      />
      <span className="pointer-events-none absolute inset-0 rounded-full bg-switch transition-colors duration-150 peer-checked:bg-accent peer-focus-visible:outline-2 peer-focus-visible:outline-offset-2 peer-focus-visible:outline-accent peer-disabled:opacity-45 after:absolute after:top-0.5 after:left-0.5 after:h-4.5 after:w-5.5 after:rounded-full after:bg-on-badge after:shadow-raised after:transition-transform after:duration-200 after:ease-[cubic-bezier(0.2,0.8,0.2,1)] peer-checked:after:translate-x-3" />
    </span>
  );
}

/** What most people need not read, folded away under a line that says what it is. */
export function Disclosure({ summary, children, open }: { summary: ReactNode; children: ReactNode; open?: boolean }) {
  return (
    <details className="group min-w-0" open={open}>
      <summary className="flex min-h-11 rail:pointer-fine:min-h-7 cursor-pointer list-none items-center gap-2 px-1 text-muted hover:text-ink [&::-webkit-details-marker]:hidden">
        <span className="flex -rotate-90 transition-transform duration-150 group-open:rotate-0">
          <ChevronDownIcon />
        </span>
        <span>{summary}</span>
      </summary>
      <div className="flex min-w-0 flex-col gap-3 pt-1 pr-1 pb-2 pl-8">{children}</div>
    </details>
  );
}
