import { listen } from "@tauri-apps/api/event";

/**
 * The app event bus (mirror of `src-tauri/src/events.rs`). The backend sends every app-wide
 * notification as one Tauri event, `sky://event`, carrying `{ topic, payload, ts }`. Streams that
 * belong to one IPC call (chat tokens, pull progress) keep their own `Channel` and never use the
 * bus.
 */
export const SKY_EVENT = "sky://event";

/** The fixed topic namespaces, in the order of `Namespace::ALL` in `events.rs`. */
export const EVENT_NAMESPACES = [
  "chat",
  "pull",
  "permission",
  "voice",
  "capture",
  "agent",
  "stop",
  "resources",
] as const;

export type EventNamespace = (typeof EVENT_NAMESPACES)[number];

/** `<namespace>.<name>`, where the name is one or more dot-separated camelCase segments. */
export type SkyTopic = `${EventNamespace}.${string}`;

/** What `onSkyEvent` accepts: every event (`*`), a namespace, or a topic or topic prefix. */
export type TopicPattern = "*" | EventNamespace | SkyTopic;

export interface SkyEvent<P = unknown> {
  topic: SkyTopic;
  payload: P;
  /** Emit time, Unix milliseconds. */
  ts: number;
}

export type SkyEventHandler<P = unknown> = (event: SkyEvent<P>) => void;
export type Unsubscribe = () => void;

/** The subset of `@tauri-apps/api/event`'s `listen` that `onSkyEvent` needs. */
export type ListenFn = (
  event: string,
  handler: (event: { payload: unknown }) => void,
) => Promise<() => void>;

const SEGMENT = /^[a-z][a-zA-Z0-9]*$/;
const NAMESPACES: ReadonlySet<string> = new Set(EVENT_NAMESPACES);

/** Whether `topic` is a well-formed topic: a known namespace and at least one name segment. */
export function isSkyTopic(topic: string): topic is SkyTopic {
  const [namespace = "", ...name] = topic.split(".");
  return NAMESPACES.has(namespace) && name.length > 0 && name.every((s) => SEGMENT.test(s));
}

/** Whether `pattern` is `*`, a known namespace, or a well-formed topic. */
export function isTopicPattern(pattern: string): pattern is TopicPattern {
  return pattern === "*" || NAMESPACES.has(pattern) || isSkyTopic(pattern);
}

/**
 * Whether `topic` is selected by `pattern`: `*` selects everything; otherwise the pattern selects
 * the topic itself and every topic below it, segment by segment (`chat` selects `chat.title` and
 * `chat.title.changed`; `chat.title` does not select `chat.titleChanged`).
 */
export function topicMatches(pattern: TopicPattern, topic: string): boolean {
  if (pattern === "*") return true;
  return topic === pattern || topic.startsWith(`${pattern}.`);
}

/** Checks the shape of a bus payload; anything else is ignored. */
export function parseSkyEvent(value: unknown): SkyEvent | undefined {
  if (typeof value !== "object" || value === null) return undefined;
  const { topic, payload, ts } = value as Record<string, unknown>;
  if (typeof topic !== "string" || !isSkyTopic(topic)) return undefined;
  if (typeof ts !== "number" || !Number.isFinite(ts) || ts < 0) return undefined;
  return { topic, payload, ts };
}

/**
 * Calls `handler` for every bus event whose topic `pattern` selects (see `topicMatches`).
 *
 * Returns a function that stops the subscription. It can be called at once, also before the
 * underlying listener is registered (as a React effect cleanup may do); calling it more than once
 * does nothing. If registering fails (for example outside the Tauri window), `onError` is told and
 * the handler is never called.
 *
 * The handler's payload type is the caller's claim: the bus does not check payload shapes.
 */
export function onSkyEvent<P = unknown>(
  pattern: TopicPattern,
  handler: SkyEventHandler<P>,
  options: { listen?: ListenFn; onError?: (error: unknown) => void } = {},
): Unsubscribe {
  if (!isTopicPattern(pattern)) {
    throw new Error(`invalid event topic pattern: ${JSON.stringify(pattern)}`);
  }
  const register: ListenFn = options.listen ?? listen;
  let active = true;
  let unlisten: (() => void) | undefined;

  register(SKY_EVENT, ({ payload }) => {
    if (!active) return;
    const event = parseSkyEvent(payload);
    if (event && topicMatches(pattern, event.topic)) handler(event as SkyEvent<P>);
  }).then(
    (stop) => {
      if (active) unlisten = stop;
      else stop();
    },
    (error: unknown) => {
      active = false;
      options.onError?.(error);
    },
  );

  return () => {
    if (!active) return;
    active = false;
    unlisten?.();
    unlisten = undefined;
  };
}
