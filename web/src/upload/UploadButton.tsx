import { useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useRef } from "react";
import { t } from "../i18n";
import { Button, circle, UploadIcon } from "../ui";
import { ACCEPT, chosen } from "./files";
import { nameOf, usePlace } from "./place";
import { upload, type Destination } from "./uploads";

/** The browser's file picker, opened by `open`; what is chosen goes to `to`, then `onChosen`. */
export function useUploadPicker(to: Destination | null, onChosen?: () => void) {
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
        const files = chosen(event.target.files ?? []);
        if (to !== null) {
          upload(client, to, files);
          if (files.length > 0) onChosen?.();
        }
        // The same files can be chosen again.
        event.target.value = "";
      }}
    />
  );
  return { picker, open: () => input.current?.click() };
}

/** Upload in the toolbar above the photos. */
export function UploadButton({ to }: { to: Destination }) {
  const { picker, open } = useUploadPicker(to);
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

/** Upload under the words of an empty library or album, where files can be added to it. `main`: what stands before it as the main button. */
export function UploadHere({ main }: { main?: ReactNode }) {
  const to = usePlace();
  const { picker, open } = useUploadPicker(to);
  if (to === null && main === undefined) return null;
  return (
    <div className="-mt-12 flex flex-wrap justify-center gap-3 px-4 pb-16">
      {main}
      {to === null ? null : (
        <>
          <Button {...(main === undefined ? { variant: "go" } : {})} onClick={open}>
            <UploadIcon size={18} />
            {t("upload.upload")}
          </Button>
          {picker}
        </>
      )}
    </div>
  );
}
