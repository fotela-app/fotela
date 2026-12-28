// A name typed, with the people of the library that it matches offered below it as buttons: Enter takes the first
// (marked), the arrows go down into the others; where a new person may be made, the typed name itself is offered.
import { useId, useRef, useState } from "react";
import type { NamedPerson } from "../api/shapes";
import { t } from "../i18n";
import { inputClass } from "../ui";
import { checkName } from "./answers";
import { FaceCrop } from "./FaceCrop";

export type Pick = { person: NamedPerson } | { name: string };

const SHOWN = 6;

/** The people whose name holds the text, those whose name starts with it first; with no text, the first few. */
export function matching(people: readonly NamedPerson[], text: string): NamedPerson[] {
  const wanted = text.trim().toLocaleLowerCase();
  if (wanted === "") return people.slice(0, SHOWN);
  const named = people.filter((one) => one.name.toLocaleLowerCase().includes(wanted));
  const starts = named.filter((one) => one.name.toLocaleLowerCase().startsWith(wanted));
  return [...starts, ...named.filter((one) => !starts.includes(one))].slice(0, SHOWN);
}

/** What the text offers, in order: a person of exactly that name first (a name someone has is that person, not a second one), then the others it matches, then a new person. */
export function offered(people: readonly NamedPerson[], text: string, allowNew: boolean): Pick[] {
  const typed = checkName(text);
  const exact = typed === null ? undefined : people.find((one) => one.name.toLocaleLowerCase() === typed.toLocaleLowerCase());
  return [
    ...(exact === undefined ? [] : [{ person: exact }]),
    ...matching(people, text)
      .filter((one) => one !== exact)
      .map((person) => ({ person })),
    ...(allowNew && typed !== null && exact === undefined ? [{ name: typed }] : []),
  ];
}

export function PersonPicker({
  people,
  label,
  allowNew,
  onPick,
  autoFocus = false,
}: {
  people: readonly NamedPerson[];
  label: string;
  /** Whether a name no one has makes a new person. */
  allowNew: boolean;
  onPick(pick: Pick): void;
  autoFocus?: boolean;
}) {
  const id = useId();
  const [text, setText] = useState("");
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLUListElement>(null);
  const options = offered(people, text, allowNew);
  const focusOption = (index: number) => list.current?.querySelectorAll("button")[index]?.focus();
  const choose = (pick: Pick | undefined) => {
    if (pick === undefined) return;
    onPick(pick);
    setText("");
  };
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <label htmlFor={`${id}-input`} className="font-semibold">
        {label}
      </label>
      <input
        id={`${id}-input`}
        ref={input}
        autoComplete="off"
        autoFocus={autoFocus}
        translate="no"
        className={inputClass}
        value={text}
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            choose(options[0]);
          } else if (event.key === "ArrowDown" && options.length > 0) {
            event.preventDefault();
            focusOption(0);
          } else if (event.key === "Escape") {
            event.currentTarget.blur();
          }
        }}
      />
      <ul ref={list} className="m-0 flex list-none flex-col gap-1 p-0">
        {options.map((pick, index) => (
          <li key={"person" in pick ? pick.person.person_id : "new"}>
            <button
              type="button"
              onClick={() => choose(pick)}
              onKeyDown={(event) => {
                if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
                event.preventDefault();
                if (event.key === "ArrowDown") focusOption(index + 1);
                else if (index === 0) input.current?.focus();
                else focusOption(index - 1);
              }}
              className={`flex min-h-11 w-full min-w-0 cursor-pointer items-center gap-3 rounded-[7px] border-0 px-2.25 py-0.75 text-left text-base hover:bg-hover rail:pointer-fine:min-h-9.5 ${
                index === 0 && text.trim() !== "" ? "bg-tint text-tint-ink" : "bg-transparent text-ink"
              }`}
            >
              {"person" in pick ? (
                <>
                  <FaceCrop face={pick.person.cover} size={32} />
                  <span translate="no" className="min-w-0 flex-1 break-words">
                    {pick.person.name}
                  </span>
                  <span data-format className="text-xs text-muted">
                    {t("faces.photos", { count: pick.person.faces })}
                  </span>
                </>
              ) : (
                <span className="min-w-0 flex-1 break-words">{t("faces.pickerNew", { name: pick.name })}</span>
              )}
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}
