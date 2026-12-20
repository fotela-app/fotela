import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { formatPercent, t } from "../../i18n";
import { SelectionTools } from "../../organise/SelectionBar";
import { useScope, useSelectionCount } from "../../organise/selection";
import { LibraryPill } from "../../shell/LibraryPicker";
import { SearchBox } from "../../shell/SearchBox";
import { useWide } from "../../shell/useWide";
import { usePlaceHere } from "../../upload/place";
import { UploadButton } from "../../upload/UploadButton";
import { SIZE } from "./layout";
import { BAR } from "./place";
import { setSize, useSize } from "./size";

/** The slider that makes the rows of photos higher or lower, in every grid, kept in the browser (`size.ts`). */
function SizeSlider() {
  const size = useSize();
  return (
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
      className="mx-3 h-4 w-14 min-[720px]:w-22 cursor-pointer appearance-none rounded-full bg-transparent bg-[linear-gradient(var(--edge),var(--edge))] bg-[length:100%_3px] bg-center bg-no-repeat [&::-moz-range-thumb]:size-3 [&::-moz-range-thumb]:rounded-full [&::-moz-range-thumb]:border-0 [&::-moz-range-thumb]:bg-accent [&::-moz-range-thumb]:shadow-[0_0_0_3px_var(--bg)] [&::-webkit-slider-thumb]:size-3 [&::-webkit-slider-thumb]:appearance-none [&::-webkit-slider-thumb]:rounded-full [&::-webkit-slider-thumb]:bg-accent [&::-webkit-slider-thumb]:shadow-[0_0_0_3px_var(--bg)]"
    />
  );
}

/**
 * The bar above the photos of a library (the dated timeline, no date, and the collections that share their grid): the
 * library at the left; at the right Search, the size slider and Upload (for someone who may add to the library) or, while anything is selected on a screen wider than a phone, how
 * many with Clear and what can be done to them (on a phone the selection's bar takes the top bar's place). `children`
 * go under its row: the dated timeline's range heading, a collection's heading (`collection/Heading.tsx`). It is kept
 * under the top bar while the photos scroll under it, and it keeps its height. Its edges are the photos' (a little
 * further in on a phone, where theirs is the screen's). `onTop` is told where the photos start being seen: its bottom,
 * from the top of the window. Without a library and with nothing at its right (a shared album on a phone) its row is
 * not there, and with no `children` either, nor is it.
 */
export function Toolbar({
  slug,
  sized,
  gutter,
  onTop,
  children,
}: {
  slug: string;
  /** Whether there are photos to size. */
  sized: boolean;
  /** The photos' own space at the sides (the dated timeline leaves room for its scrubber), for the toolbar to keep to. */
  gutter: string;
  /** Stable across renders. */
  onTop: (top: number) => void;
  children?: ReactNode;
}) {
  const wide = useWide();
  const count = useSelectionCount();
  const scope = useScope();
  const selecting = count > 0 && scope !== null;
  const place = usePlaceHere(slug);
  // On a phone, while the search field is open across the row.
  const [searching, setSearching] = useState(false);
  const tools = wide && (selecting || sized);
  // Without a library and nothing at its right (a shared album on a phone), the row is not there: only `children` are.
  const row = slug !== "" || tools;
  const empty = !row && children === undefined;
  const box = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = box.current;
    if (element === null) {
      onTop(BAR);
      return;
    }
    const read = () => onTop(BAR + Math.round(element.getBoundingClientRect().height));
    read();
    const observer = new ResizeObserver(read);
    observer.observe(element);
    return () => observer.disconnect();
  }, [onTop, empty]);
  if (empty) return null;
  return (
    <div ref={box} data-toolbar className={`sticky top-14 z-20 bg-bg ${gutter}`}>
      <div className="px-2 rail:px-0">
        {row ? (
          <div className="relative flex h-14 items-center gap-3 rail:h-16">
            {slug === "" || searching ? null : <LibraryPill slug={slug} short={wide && selecting} />}
            <div className="ml-auto flex min-w-0 items-center gap-2">
              {slug === "" || selecting ? null : <SearchBox key={slug} slug={slug} onShown={setSearching} />}
              {wide && selecting ? <SelectionTools /> : wide && sized ? <SizeSlider /> : null}
              {place === null || selecting || searching ? null : <UploadButton to={place} />}
            </div>
          </div>
        ) : (
          <div className="h-3" />
        )}
        {children}
      </div>
    </div>
  );
}
