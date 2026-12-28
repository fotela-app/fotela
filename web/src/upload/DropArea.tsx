import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { t } from "../i18n";
import { UploadIcon, useSidebar } from "../ui";
import { dropped } from "./files";
import { nameOf, usePlace } from "./place";
import { upload } from "./uploads";

const holdsFiles = (event: DragEvent) => event.dataTransfer?.types.includes("Files") === true;

/**
 * The whole window takes files dragged onto it, where they can be added, and says where they go before they are let go.
 * Anywhere else (and over a dialog or an open photo) they are refused: a browser would otherwise leave the page to show
 * the file, and end an upload with it.
 */
export function DropArea() {
  const client = useQueryClient();
  const to = usePlace();
  const [over, setOver] = useState(false);
  const beside = useSidebar();
  useEffect(() => {
    // A photo of the page itself being dragged: a browser says that it holds a file too.
    let own = false;
    const onStart = () => {
      own = true;
    };
    const onEnd = () => {
      own = false;
    };
    const taken = () => !own && to !== null && document.querySelector("dialog[open]") === null;
    const onOver = (event: DragEvent) => {
      if (!holdsFiles(event)) return;
      event.preventDefault();
      const take = taken();
      event.dataTransfer!.dropEffect = take ? "copy" : "none";
      setOver(take);
    };
    const onLeave = (event: DragEvent) => {
      // Only when it leaves the window, not from one element to the next.
      if (event.relatedTarget === null) setOver(false);
    };
    const onDrop = (event: DragEvent) => {
      if (!holdsFiles(event)) return;
      event.preventDefault();
      setOver(false);
      if (to !== null && taken()) void dropped(event.dataTransfer!).then((files) => upload(client, to, files));
    };
    window.addEventListener("dragstart", onStart);
    window.addEventListener("dragend", onEnd);
    window.addEventListener("dragenter", onOver);
    window.addEventListener("dragover", onOver);
    window.addEventListener("dragleave", onLeave);
    window.addEventListener("drop", onDrop);
    return () => {
      window.removeEventListener("dragstart", onStart);
      window.removeEventListener("dragend", onEnd);
      window.removeEventListener("dragenter", onOver);
      window.removeEventListener("dragover", onOver);
      window.removeEventListener("dragleave", onLeave);
      window.removeEventListener("drop", onDrop);
    };
  }, [client, to]);
  if (!over || to === null) return null;
  return (
    <div data-drop className={`pointer-events-none fixed inset-0 z-30 bg-bg/85 p-4 ${beside.shown && beside.room ? "side:left-59" : ""}`}>
      <div className="flex h-full flex-col items-center justify-center gap-1.5 rounded-xl border-2 border-dashed border-accent p-4 text-center">
        <span className="text-accent">
          <UploadIcon size={32} />
        </span>
        <p className="m-0 text-2xl font-semibold break-words text-accent">{t("upload.dropTo", { name: nameOf(to) })}</p>
        <p className="m-0">{t("upload.dropWhat")}</p>
      </div>
    </div>
  );
}
