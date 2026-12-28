// The controls that float over photos, as class strings: they go on buttons, links and labels alike. 32 px high for a
// mouse, 44 for a finger and on a phone.

/** A group of tools on one piece of glass. Its children are `tool`s. */
export const capsule = "glass inline-flex h-11 flex-none items-center rounded-full rail:pointer-fine:h-8";

// A state's shade is see-through, so it is painted as an image over the ground: a colour would replace the glass.
const press =
  "cursor-pointer border-0 text-ink no-underline hover:bg-[linear-gradient(var(--hover),var(--hover))] active:bg-[linear-gradient(var(--pressed),var(--pressed))] aria-expanded:bg-[linear-gradient(var(--hover),var(--hover))] aria-pressed:bg-[linear-gradient(var(--tint),var(--tint))] aria-pressed:text-tint-ink disabled:cursor-default disabled:opacity-45 aria-disabled:cursor-default aria-disabled:opacity-45";

/** One button or link of a `capsule`: an icon, or an icon and a word. For a finger it is over the capsule's hairline too: 44 px. */
export const tool = `-my-px inline-flex h-11 min-w-11 flex-none items-center justify-center gap-1.5 rounded-full bg-transparent px-2.25 whitespace-nowrap rail:pointer-fine:my-0 rail:pointer-fine:h-7.5 rail:pointer-fine:min-w-8.5 ${press}`;

/** A round button standing alone: Back, the sidebar's. */
export const circle = `glass inline-flex size-11 flex-none items-center justify-center rounded-full p-0 rail:pointer-fine:size-8 ${press}`;

/** A button of one word standing alone: Clear. */
export const word = `glass inline-flex h-11 flex-none items-center justify-center rounded-full px-3.25 font-medium whitespace-nowrap rail:pointer-fine:h-8 ${press}`;

/** The box of a menu. Whoever draws it places it. Its shadow is marked important: `glass` comes later and has its own. */
export const menuPanel = "glass flex min-w-50 flex-col rounded-xl p-1.25 text-ink shadow-panel!";

/** A row of a menu, in the accent under the pointer and with the focus, as the system's menus are. */
export const menuItem =
  "group/item flex min-h-11 w-full min-w-0 cursor-pointer items-center gap-2 rounded-[7px] border-0 bg-transparent px-2.25 py-0.75 text-left text-base text-ink no-underline hover:bg-accent hover:text-on-accent focus-visible:bg-accent focus-visible:text-on-accent focus-visible:outline-none disabled:opacity-45 rail:pointer-fine:min-h-6.5";
