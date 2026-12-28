// The disk of the Overview as one bar: what fotela keeps, what is not fotela's, and the rest free. With the computer
// hidden the bar is only what fotela keeps, and nothing of the disk is said.
import type { ServerState } from "../../api/shapes";
import { formatBytes, t } from "../../i18n";
import { Group, Rows } from "../../ui";

/** One part of the bar, and its line under it: a size not known yet is null and takes no part of the bar. */
type Part = { colour: string; name: string; bytes: number | null };

export function Disk({ state }: { state: ServerState }) {
  const { resources, originals } = state;
  const hidden = state.fixed.includes("computer");
  const { thumbnails_bytes: thumbnails, index_bytes: index, disk_total: total, disk_available: free } = resources;
  const kept: Part[] = [
    // With the originals in a storage elsewhere, only those not moved there yet are on this disk.
    originals === undefined
      ? { colour: "bg-accent", name: t("server.originalsSize"), bytes: resources.originals_bytes }
      : { colour: "bg-accent", name: t("admin.notMoved"), bytes: originals.waiting_bytes },
    { colour: "bg-accent/45", name: t("admin.derived"), bytes: thumbnails === null || index === null ? null : thumbnails + index },
  ];
  const known = kept.every((part) => part.bytes !== null);
  const own = kept.reduce((sum, part) => sum + (part.bytes ?? 0), 0);
  // A total of 0 is a disk whose size cannot be read.
  const measured = !hidden && total > 0;
  // While a figure of fotela's own is unknown, so is the rest: it would be counted as somebody else's.
  const parts: Part[] = measured
    ? [...kept, { colour: "bg-edge", name: t("admin.notFotelas"), bytes: known ? Math.max(0, total - free - own) : null }]
    : kept;
  const whole = measured ? total : own;
  // Said in words as well as in red: fotela takes no photo in once there is no room.
  const full = measured && free <= total * 0.1;
  const beside = hidden ? (known ? formatBytes(own) : null) : measured ? t(full ? "admin.almostFull" : "admin.freeOf", { free: formatBytes(free), total: formatBytes(total) }) : null;
  return (
    <Group
      title={hidden ? t("admin.keptHere") : t("server.disk")}
      action={
        beside === null ? undefined : (
          <span className={`text-xs ${full ? "font-semibold text-danger" : "text-muted"}`} data-format>
            {beside}
          </span>
        )
      }
    >
      <Rows>
        <div className="flex min-w-0 flex-col gap-3 p-3.5">
          {!hidden && total === 0 ? <p>{t("server.diskUnknown")}</p> : null}
          {whole > 0 ? (
            <div aria-hidden="true" className="flex h-3.5 gap-0.5 overflow-hidden rounded-[5px] bg-field">
              {parts.map(({ colour, name, bytes }) =>
                bytes === null || bytes === 0 ? null : <span key={name} className={`min-w-[3px] ${colour}`} style={{ width: `${(bytes / whole) * 100}%` }} />,
              )}
            </div>
          ) : null}
          <dl className="flex flex-wrap gap-x-5 gap-y-1.5 text-xs">
            {parts.map(({ colour, name, bytes }) => (
              <div key={name} className="flex items-center gap-1.75">
                <span aria-hidden="true" className={`size-2.5 flex-none rounded-[3px] ${colour}`} />
                <dt>{name}</dt>
                <dd className="font-semibold">
                  {bytes === null ? <span className="font-normal text-muted">{t("server.measuring")}</span> : <span data-format>{formatBytes(bytes)}</span>}
                </dd>
              </div>
            ))}
          </dl>
        </div>
      </Rows>
    </Group>
  );
}
