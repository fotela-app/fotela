import { useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { t } from "../i18n";
import { headingAction } from "../screens/collection/Heading";
import { Button, UploadIcon } from "../ui";
import { ACCEPT, chosen } from "./files";
import { nameOf, usePlace } from "./place";
import { upload, type Destination } from "./uploads";

/** The browser's file picker, opened by `open`; what is chosen goes to `to`. */
function usePicker(to: Destination | null) {
  const client = useQueryClient();
  const input = useRef<HTMLInputElement>(null);
  const picker = (
    <input
      ref={input}
      type="file"
      multiple
      hidden
      accept={ACCEPT}
      data-testid="upload-files"
      onChange={(event) => {
        if (to !== null) upload(client, to, chosen(event.target.files ?? []));
        // The same files can be chosen again.
        event.target.value = "";
      }}
    />
  );
  return { picker, open: () => input.current?.click() };
}

/** Upload in the toolbar above the photos: its word from 1100 px, its icon alone below, round on a phone. */
export function UploadButton({ to }: { to: Destination }) {
  const { picker, open } = usePicker(to);
  const label = t("upload.uploadTo", { name: nameOf(to) });
  return (
    <>
      <button
        type="button"
        onClick={open}
        aria-label={label}
        title={label}
        className={`${headingAction("go")} max-wide:px-2.5 max-rail:w-11 max-rail:justify-center max-rail:rounded-full max-rail:bg-transparent max-rail:px-0 max-rail:text-ink`}
      >
        <UploadIcon size={18} />
        <span className="max-wide:hidden">{t("upload.upload")}</span>
      </button>
      {picker}
    </>
  );
}

/** Upload under the words of an empty library or album, where files can be added to it. */
export function UploadHere() {
  const to = usePlace();
  const { picker, open } = usePicker(to);
  if (to === null) return null;
  return (
    <div className="-mt-12 flex justify-center pb-16">
      <Button variant="go" onClick={open}>
        <UploadIcon size={18} />
        {t("upload.upload")}
      </Button>
      {picker}
    </div>
  );
}
