import type { AccountChange } from "../api/queries";
import type { ManagedAccount } from "../api/shapes";

type Form = { name: string; role: string; disabled: boolean; password: string; levels: Record<string, string> };

/** Only what differs. `grants` is the whole new list (those with a level), present only when a level differs from the one held. */
export function accountChange(held: ManagedAccount, form: Form, own: boolean): AccountChange | null {
  const change: AccountChange = {};
  const name = form.name.trim();
  if (name !== held.name) change.name = name;
  if (!own && form.role !== held.role) change.role = form.role;
  if (!own && form.disabled !== held.disabled) change.disabled = form.disabled;
  if (form.password !== "") change.password = form.password;
  if (held.role === "member") {
    const heldLevel = new Map(held.grants.map((grant) => [grant.library, grant.level]));
    const shown = Object.keys(form.levels);
    if (shown.some((library) => form.levels[library] !== (heldLevel.get(library) ?? ""))) {
      const grants: { library: string; level: string }[] = [];
      for (const grant of held.grants) {
        const level = Object.hasOwn(form.levels, grant.library) ? form.levels[grant.library] : grant.level;
        if (level !== undefined && level !== "") grants.push({ library: grant.library, level });
      }
      for (const library of shown) {
        const level = form.levels[library];
        if (!heldLevel.has(library) && level !== undefined && level !== "") grants.push({ library, level });
      }
      change.grants = grants;
    }
  }
  return Object.keys(change).length === 0 ? null : change;
}
