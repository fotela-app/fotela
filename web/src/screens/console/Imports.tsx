// /admin/imports: everything that comes in by itself or from elsewhere.
import { Link } from "@tanstack/react-router";
import { useWatch } from "../../api/queries";
import { t } from "../../i18n";
import { useAdministrator } from "../../shell/SettingsFrame";
import { FromAnotherService } from "./Moving";
import { ConsolePage } from "./parts";
import { WatchedFolders } from "./Watched";

export function Imports() {
  const administrator = useAdministrator();
  const watch = useWatch({ enabled: administrator });
  return (
    <ConsolePage title={t("watched.pageTitle")} query={watch}>
      {() => (
        <>
          <WatchedFolders />
          <FromAnotherService />
          <p className="px-1 text-xs text-muted">
            {t("watched.elsewhere")}{" "}
            <Link to="/admin/$section" params={{ section: "libraries" }} search={(search) => search} className="underline">
              {t("watched.elsewhereLink")}
            </Link>
            {t("watched.elsewhereEnd")}
          </p>
        </>
      )}
    </ConsolePage>
  );
}
