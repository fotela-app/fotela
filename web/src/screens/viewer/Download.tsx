import type { Item } from "../../api/shapes";
import { t } from "../../i18n";
import { DownloadIcon } from "../../ui";
import { typeLabel } from "../timeline/groups";
import { Menu, menuEntry } from "./Menu";
import { OriginalLink } from "./Stage";

/** Whether the server can make a JPEG copy: it decodes what its thumbnail needs, so `thumb` says a decoder is present. */
export function hasCopy(item: Item): boolean {
  return item.thumb && (item.mime === "image/heic" || item.mime === "image/x-adobe-dng");
}

/**
 * The one download action of the viewer. It saves the original; for a photo the server can also give as a JPEG
 * copy, it opens a menu whose first item is still the original.
 */
export function Download({ item, className }: { item: Item; className: string }) {
  if (!hasCopy(item)) {
    return (
      <OriginalLink item={item} title={t("viewer.downloadOriginal")} className={className}>
        <DownloadIcon size={20} />
        <span className="sr-only">{t("viewer.download")}</span>
      </OriginalLink>
    );
  }
  return (
    <Menu label={t("viewer.download")} icon={<DownloadIcon size={20} />} className={className}>
      {(close) => <DownloadEntries item={item} close={close} />}
    </Menu>
  );
}

/**
 * The original, and the JPEG copy where there is one, as items of a menu: Download's own, or (`inMore`) the first items
 * of the toolbar's `···` menu on a phone, whose bar keeps four actions as the mockup's.
 */
export function DownloadEntries({ item, close, inMore = false }: { item: Item; close: () => void; inMore?: boolean }) {
  return (
    <>
      <OriginalLink item={item} className={menuEntry} role="menuitem" onClick={close}>
        {inMore ? t("viewer.downloadOriginal") : t("viewer.originalOf", { type: typeLabel(item) ?? "" })}
      </OriginalLink>
      {hasCopy(item) ? (
        <a
          role="menuitem"
          href={`/api/v1/assets/${encodeURIComponent(item.id)}/jpeg`}
          download=""
          title={t("viewer.jpegCopyTitle")}
          onClick={close}
          className={menuEntry}
        >
          {t("viewer.jpegCopy")}
        </a>
      ) : null}
    </>
  );
}
