import { useEffect, useRef, useState } from "react";
import { t } from "../../i18n";
import { Button, inputClass } from "../../ui";

/** The link the page builds from its own origin and a token; the token stays in the fragment. */
export function linkFor(kind: "join" | "reset", token: string): string {
  return `${window.location.origin}/${kind}#${token}`;
}

/** A link in a read-only field with a button that copies it, or selects it where the clipboard says no. */
export function LinkBox({ link }: { link: string }) {
  const input = useRef<HTMLInputElement>(null);
  const [copied, setCopied] = useState(false);
  const [refused, setRefused] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);

  const select = () => {
    input.current?.focus();
    input.current?.select();
  };
  const copy = () => {
    const clipboard = typeof navigator === "undefined" ? undefined : navigator.clipboard;
    if (!clipboard || typeof clipboard.writeText !== "function") {
      setRefused(true);
      select();
      return;
    }
    clipboard.writeText(link).then(
      () => {
        setRefused(false);
        setCopied(true);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => setCopied(false), 2000);
      },
      () => {
        setRefused(true);
        select();
      },
    );
  };
  return (
    <div className="flex min-w-0 flex-col gap-2">
      <div className="flex min-w-0 flex-wrap gap-2">
        <input
          ref={input}
          readOnly
          value={link}
          translate="no"
          aria-label={t("invite.linkLabel")}
          onFocus={(event) => event.currentTarget.select()}
          className={`${inputClass} min-w-0 flex-1 basis-48`}
        />
        <Button onClick={copy}>{copied ? t("invite.copied") : t("invite.copy")}</Button>
      </div>
      {refused ? (
        <output className="text-muted">
          {t("invite.selectIt")}
        </output>
      ) : null}
    </div>
  );
}
