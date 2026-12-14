let kept: string | null = null;

/** The token of the address's fragment, read once per page load and kept only in memory; the fragment is taken out of the address (and the history entry replaced) the first time. Later calls give the same token. "" when there was none. */
export function takeToken(): string {
  if (kept !== null) return kept;
  kept = window.location.hash.replace(/^#/, "");
  if (window.location.hash !== "") {
    window.history.replaceState(window.history.state, "", window.location.pathname);
  }
  return kept;
}

/** Forgets the token kept in memory (after it was used). */
export function forgetToken(): void {
  kept = null;
}
