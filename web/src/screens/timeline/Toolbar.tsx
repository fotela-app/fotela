import { useLayoutEffect, useRef, useState } from "react";
import { useLibraries } from "../../api/queries";
import { formatPercent, t } from "../../i18n";
import { ClearSelection, SelectionTools } from "../../organise/SelectionBar";
import { useScope, useSelectionCount } from "../../organise/selection";
import { LibraryPill } from "../../shell/LibraryPicker";
import { SearchBox } from "../../shell/SearchBox";
import { useWide } from "../../shell/useWide";
import { capsule, type Heading, MinusIcon, PageBar, PlusIcon } from "../../ui";
import { usePlaceHere } from "../../upload/place";
import { UploadButton } from "../../upload/UploadButton";
import { SIZE } from "./layout";
import { BAR } from "./place";
import { setSize, useSize } from "./size";

/** The slider that makes the rows of photos higher or lower, in every grid, kept in the browser (`size.ts`). */
function SizeSlider() {
  const size = useSize();
  const filled = { "--v": `${((size - SIZE.min) / (SIZE.max - SIZE.min)) * 100}%` } as React.CSSProperties;
  return (
    <span className={`${capsule} gap-1.75 px-2.5 text-muted has-focus-visible:outline-2 has-focus-visible:outline-accent`}>
      <MinusIcon size={12} />
      <input
        type="range"
        min={SIZE.min}
        max={SIZE.max}
        step={SIZE.step}
        value={size}
        aria-label={t("timeline.size")}
        title={t("timeline.size")}
        aria-valuetext={formatPercent(size * 100)}
        onChange={(event) => setSize(Number(event.currentTarget.value))}
        style={filled}
        className="m-0 h-4 w-15 cursor-pointer appearance-none rounded-lg bg-transparent bg-[linear-gradient(var(--accent),var(--accent)),linear-gradient(var(--pressed),var(--pressed))] bg-[length:var(--v)_4px,100%_4px] bg-[position:0_50%,0_50%] bg-no-repeat outline-none @min-[860px]:w-21 pointer-coarse:h-8 [&::-moz-range-thumb]:h-3.5 [&::-moz-range-thumb]:w-5 [&::-moz-range-thumb]:rounded-lg [&::-moz-range-thumb]:border-0 [&::-moz-range-thumb]:bg-on-badge [&::-moz-range-thumb]:shadow-raised [&::-webkit-slider-thumb]:h-3.5 [&::-webkit-slider-thumb]:w-5 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-lg [&::-webkit-slider-thumb]:bg-on-badge [&::-webkit-slider-thumb]:shadow-raised"
      />
      <PlusIcon size={12} />
    </span>
  );
}

/** Under the title of a library's photos: which library, and how many they are. */
export function LibraryLine({ slug, of }: { slug: string; of: "dated" | "undated" }) {
  const library = useLibraries().data?.find((one) => one.slug === slug);
  if (library === undefined) return null;
  return (
    <>
      <span translate="no">{library.name}</span> · {t("timeline.photos", { count: library[of] })}
    </>
  );
}

/**
 * The toolbar of a library's photos (the dated timeline, no date, and the collections that share their grid): what
 * `heading` says at the left; at the right the library, the size of the photos, Upload (for someone who may add to the
 * library) and Search. A collection inside another list (`heading.back`) has no choice of library. While anything is
 * selected it says how many, with what can be done to them. It keeps its height, and the photos scroll under it:
 * `onTop` is told where they start being seen, its bottom from the top of the window.
 */
export function Toolbar({
  slug,
  sized,
  heading,
  onTop,
}: {
  /** "" where no library is asked (a shared album): only `heading` and the size are shown. */
  slug: string;
  /** Whether there are photos to size. */
  sized: boolean;
  heading: Heading;
  /** Stable across renders. */
  onTop: (top: number) => void;
}) {
  const wide = useWide();
  const count = useSelectionCount();
  const selecting = useScope() !== null && count > 0;
  const place = usePlaceHere(slug);
  // On a phone, while the search field is open across the bar.
  const [searching, setSearching] = useState(false);
  const inside = heading.back !== undefined;
  // Drawn here, before Upload and Search, which stay where they are on every page.
  const { actions, ...said } = heading;
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = box.current;
    if (element === null) return;
    const read = () => onTop(BAR + Math.round(element.getBoundingClientRect().height));
    read();
    const observer = new ResizeObserver(read);
    observer.observe(element);
    return () => observer.disconnect();
  }, [onTop]);
  const over = selecting
    ? {
        title: t("organise.selected", { count }),
        ...(wide ? { subtitle: t("organise.rangeHint") } : { back: <ClearSelection /> }),
      }
    : searching
      ? { title: null }
      : undefined;
  return (
    <PageBar ref={box} heading={said} over={over}>
      {selecting ? (
        <>
          <SelectionTools />
          {wide ? <ClearSelection /> : null}
        </>
      ) : (
        <>
          {slug === "" || searching || inside ? null : <LibraryPill slug={slug} />}
          {wide && sized ? <SizeSlider /> : null}
          {searching ? null : actions}
          {/* On a phone a collection's own tools leave room for Upload only where the files go into it. */}
          {place === null || searching || (!wide && inside && place.album === undefined) ? null : <UploadButton to={place} />}
          {slug === "" || (!wide && inside) ? null : <SearchBox key={slug} slug={slug} onShown={setSearching} />}
        </>
      )}
    </PageBar>
  );
}
