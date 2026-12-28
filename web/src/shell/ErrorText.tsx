import { ApiError } from "../api/client";
import { t } from "../i18n";

// 503 is the server saying why for now (too many logins waiting, shutting down), not that it failed.
const failed = (status: number) => status >= 500 && status !== 503;

/** The sentence for an error: ours, except for the server's own sentence about a request it refused. */
export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.kind === "network") return t("common.unreachable");
    if (error.status === 429) {
      return error.retryAfter !== null ? t("common.waitSeconds", { count: error.retryAfter }) : t("common.wait");
    }
    if (failed(error.status)) return t("common.serverFailed");
    if (error.code === "sign_in_again") return t("outside.againEnded");
    return error.message;
  }
  return t("common.unexpected");
}

export function ErrorText({ error }: { error: unknown }) {
  if (error === null || error === undefined) return null;
  if (error instanceof ApiError && error.loggedOut) return null;
  const answer =
    error instanceof ApiError && error.kind === "answer" && error.status !== 429 && !failed(error.status) && error.code !== "sign_in_again" ? error : null;
  return (
    <p role="alert" className="break-words text-danger">
      {answer ? (
        <span lang="en" translate="no">
          {answer.message}
        </span>
      ) : (
        errorMessage(error)
      )}
    </p>
  );
}
