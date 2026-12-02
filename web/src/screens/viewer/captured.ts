const FORM = /^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(?::(\d{2}))?$/;

/** The value of a `datetime-local` field for a capture time; seconds kept, empty when there is none. */
export function toInput(captured: string | undefined): string {
  if (captured === undefined) return "";
  const found = FORM.exec(captured);
  return found === null ? "" : `${found[1]}T${found[2]}:${found[3] ?? "00"}`;
}

/** `YYYY-MM-DDTHH:MM:SS` from a field's value (`:00` added when the browser gave no seconds); null for empty or malformed. */
export function fromInput(value: string): string | null {
  const found = FORM.exec(value);
  if (found === null) return null;
  const [, day, minutes, seconds] = found;
  const [hour, minute] = minutes!.split(":").map(Number);
  if (hour! > 23 || minute! > 59 || Number(seconds ?? "0") > 59) return null;
  const date = new Date(`${day}T00:00:00Z`);
  if (Number.isNaN(date.getTime()) || date.toISOString().slice(0, 10) !== day) return null;
  return `${day}T${minutes}:${seconds ?? "00"}`;
}
