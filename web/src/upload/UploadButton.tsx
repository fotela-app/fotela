import { useQueryClient } from "@tanstack/react-query";
import { useRef } from "react";
import { t } from "../i18n";
import { Button, circle, UploadIcon } from "../ui";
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

/** Upload in the toolbar above the photos. */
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
        className={circle}
      >
        <UploadIcon size={18} />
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
