import { useNavigate, useRouterState } from "@tanstack/react-router";
import { useLeaveAlbum, useLeaveLibrary } from "../api/queries";
import { t } from "../i18n";
import { ErrorText } from "../shell/ErrorText";
import { Button, Dialog } from "../ui";

// Every address of the page that names a library second (`/{area}/{slug}…`, as in `paths.json`).
export const libraryAreas = new Set(["photos", "favorites", "no-date", "albums", "people", "faces", "tags", "tag", "duplicates", "trash"]);

type Props =
  | { kind: "library"; slug: string; name: string; onClose: () => void }
  | { kind: "album"; albumId: string; name: string; onClose: () => void };

/** The question before leaving a shared library or album; after it, a person looking at the thing leaving goes elsewhere. */
export function LeaveDialog(props: Props) {
  const navigate = useNavigate();
  const pathname = useRouterState({ select: (state) => state.location.pathname });
  const leaveLibrary = useLeaveLibrary();
  const leaveAlbum = useLeaveAlbum();
  const action = props.kind === "library" ? leaveLibrary : leaveAlbum;
  const { onClose } = props;

  const leave = () => {
    const done = () => {
      onClose();
      if (props.kind === "library") {
        const parts = pathname.split("/").filter((part) => part !== "");
        const first = parts[0];
        if (first !== undefined && libraryAreas.has(first) && parts[1] === props.slug) void navigate({ to: "/", replace: true });
      } else if (pathname === `/shared/${props.albumId}` || pathname.startsWith(`/shared/${props.albumId}/`)) {
        void navigate({ to: "/shared", replace: true });
      }
    };
    if (props.kind === "library") leaveLibrary.mutate(props.slug, { onSuccess: done });
    else leaveAlbum.mutate(props.albumId, { onSuccess: done });
  };

  return (
    <Dialog title={t("shared.leaveAsk", { name: props.name })} onClose={onClose}>
      <div className="mt-4 flex min-w-0 flex-col gap-3.5">
        <p>{props.kind === "library" ? t("shared.leaveLibrary") : t("shared.leaveAlbum")}</p>
        <ErrorText error={action.error} />
        <div className="flex flex-wrap justify-end gap-3">
          <Button onClick={onClose}>{t("common.cancel")}</Button>
          <Button variant="bad" disabled={action.isPending} onClick={leave}>
            {t("shared.leave")}
          </Button>
        </div>
      </div>
    </Dialog>
  );
}
