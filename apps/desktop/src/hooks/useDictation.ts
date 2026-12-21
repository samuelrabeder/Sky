import { useCallback, useEffect, useRef, useState } from "react";
import { api, errorMessage } from "../lib/api";
import { onSkyEvent } from "../lib/events";
import { IDLE_VIEW, parseVoiceEvent, reduceDictation, type DictationView } from "../lib/voice";

interface Options {
  /** Voice input is on in the settings. Nothing is listened to otherwise. */
  enabled: boolean;
  /** A recording began (by click or by the push-to-talk key). */
  onStart: () => void;
  /** The final text of a recording. Never empty. */
  onTranscript: (text: string) => void;
}

/**
 * Follows dictation: the recording state, the input level and the live text come from `voice.*`
 * bus events. A click calls `toggle`; the push-to-talk key is held in the backend and reaches the
 * UI only as the same events.
 */
export function useDictation({ enabled, onStart, onTranscript }: Options) {
  const [view, setView] = useState<DictationView>(IDLE_VIEW);
  const handlers = useRef({ onStart, onTranscript });
  useEffect(() => {
    handlers.current = { onStart, onTranscript };
  });

  useEffect(() => {
    if (!enabled) return;
    const stop = onSkyEvent("voice", (event) => {
      const parsed = parseVoiceEvent(event);
      if (!parsed) return;
      if (parsed.kind === "state" && parsed.state === "listening") handlers.current.onStart();
      if (parsed.kind === "transcript" && parsed.text.trim() !== "") handlers.current.onTranscript(parsed.text);
      setView((prev) => reduceDictation(prev, parsed));
    });
    return () => {
      stop();
      setView(IDLE_VIEW);
    };
  }, [enabled]);

  const toggle = useCallback(() => {
    api.voiceToggle().catch((error: unknown) => {
      setView((prev) => ({ ...prev, state: "idle", level: 0, partial: "", notice: { kind: "error", message: errorMessage(error) } }));
    });
  }, []);
  const cancel = useCallback(() => {
    api.voiceCancel().catch(() => undefined);
  }, []);
  const dismissNotice = useCallback(() => {
    setView((prev) => ({ ...prev, notice: null }));
  }, []);

  return { view: enabled ? view : IDLE_VIEW, toggle, cancel, dismissNotice };
}
