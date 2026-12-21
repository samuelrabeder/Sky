import { useEffect, useRef, useState } from "react";
import { useT } from "../i18n";
import { api, errorMessage } from "../lib/api";
import { suggestedFileName, withFinalNewline } from "../lib/attachments";
import { actionButton } from "./CopyButton";

export type SaveStatus = { kind: "saved"; path: string } | { kind: "error"; message: string };

/**
 * Saves a code block through the native save dialog (ADR 0007). The path comes back from Rust; a
 * cancelled dialog leaves no message. The result is reported to the parent, which shows it.
 */
export function SaveCodeButton(props: {
  code: string;
  language: string | null;
  /** The reply is still streaming: the code may be incomplete. */
  disabled?: boolean;
  onStatus: (status: SaveStatus | null) => void;
}) {
  const t = useT().chat;
  const [pending, setPending] = useState(false);
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);

  const save = () => {
    setPending(true);
    props.onStatus(null);
    api
      .saveTextFile(suggestedFileName(props.language), withFinalNewline(props.code))
      .then((path) => {
        if (path !== null && alive.current) props.onStatus({ kind: "saved", path });
      })
      .catch((err: unknown) => {
        if (alive.current) props.onStatus({ kind: "error", message: errorMessage(err) });
      })
      .finally(() => {
        if (alive.current) setPending(false);
      });
  };

  const label = t.code.saveAs(props.language);
  return (
    <button
      type="button"
      aria-label={label}
      title={props.disabled ? t.messages.waitForReply : label}
      disabled={pending || props.disabled === true || props.code === ""}
      onClick={save}
      className={actionButton}
    >
      {t.code.save}
    </button>
  );
}
