import { describe, expect, it, vi } from "vitest";
import {
  EVENT_NAMESPACES,
  SKY_EVENT,
  isSkyTopic,
  isTopicPattern,
  onSkyEvent,
  parseSkyEvent,
  topicMatches,
  type ListenFn,
  type TopicPattern,
} from "./events";

/** A stand-in for Tauri's `listen`: records handlers and lets the test emit or fail. */
function fakeBus() {
  const handlers = new Set<(event: { payload: unknown }) => void>();
  const names: string[] = [];
  let unlistenCalls = 0;
  let settle: { resolve: () => void; reject: (e: unknown) => void } | undefined;
  const listen: ListenFn = (name, handler) => {
    names.push(name);
    return new Promise((resolve, reject) => {
      const stop = () => {
        unlistenCalls += 1;
        handlers.delete(handler);
      };
      settle = {
        resolve: () => {
          handlers.add(handler);
          resolve(stop);
        },
        reject,
      };
    });
  };
  return {
    listen,
    names,
    registered: () => handlers.size,
    unlistenCalls: () => unlistenCalls,
    async ready() {
      settle?.resolve();
      await Promise.resolve();
      await Promise.resolve();
    },
    async fail(error: unknown) {
      settle?.reject(error);
      await Promise.resolve();
      await Promise.resolve();
    },
    emit(payload: unknown) {
      for (const h of [...handlers]) h({ payload });
    },
  };
}

describe("topics", () => {
  it("lists the backend namespaces in order", () => {
    expect(EVENT_NAMESPACES).toEqual([
      "chat",
      "pull",
      "permission",
      "voice",
      "capture",
      "agent",
      "stop",
      "resources",
    ]);
  });

  it("accepts namespace.camelCase topics only", () => {
    for (const ok of ["chat.done", "resources.lowMemory", "agent.step2.started", "stop.requested"]) {
      expect(isSkyTopic(ok)).toBe(true);
    }
    for (const bad of [
      "",
      "chat",
      "chat.",
      ".chat",
      "chat..done",
      "chat.Done",
      "chat.low-memory",
      "chat.low_memory",
      "unknown.event",
      "Chat.done",
      "chat.*",
    ]) {
      expect(isSkyTopic(bad)).toBe(false);
    }
  });

  it("accepts *, namespaces and topics as patterns", () => {
    for (const ok of ["*", "chat", "resources", "chat.title", "chat.title.changed"]) {
      expect(isTopicPattern(ok)).toBe(true);
    }
    for (const bad of ["", "**", "chat.", "chat.*", "other", "resources.Low"]) {
      expect(isTopicPattern(bad)).toBe(false);
    }
  });

  it("matches by whole segments", () => {
    const cases: [TopicPattern, string, boolean][] = [
      ["*", "chat.done", true],
      ["chat", "chat.done", true],
      ["chat", "chat.title.changed", true],
      ["chat", "chatter.done", false],
      ["chat.title", "chat.title", true],
      ["chat.title", "chat.title.changed", true],
      ["chat.title", "chat.titleChanged", false],
      ["chat.title", "chat.done", false],
      ["pull", "chat.done", false],
    ];
    for (const [pattern, topic, expected] of cases) {
      expect(topicMatches(pattern, topic)).toBe(expected);
    }
  });
});

describe("parseSkyEvent", () => {
  it("keeps well-formed envelopes", () => {
    expect(parseSkyEvent({ topic: "resources.lowMemory", payload: { freeMb: 512 }, ts: 1 })).toEqual({
      topic: "resources.lowMemory",
      payload: { freeMb: 512 },
      ts: 1,
    });
    expect(parseSkyEvent({ topic: "stop.requested", payload: null, ts: 0 })).toEqual({
      topic: "stop.requested",
      payload: null,
      ts: 0,
    });
  });

  it("drops anything else", () => {
    for (const bad of [
      null,
      "chat.done",
      42,
      {},
      { topic: "chat.done", payload: 1 },
      { topic: "chat.done", payload: 1, ts: "1" },
      { topic: "chat.done", payload: 1, ts: -1 },
      { topic: "chat.done", payload: 1, ts: Number.NaN },
      { topic: "nope.done", payload: 1, ts: 1 },
      { topic: 3, payload: 1, ts: 1 },
    ]) {
      expect(parseSkyEvent(bad)).toBeUndefined();
    }
  });
});

describe("onSkyEvent", () => {
  it("listens on the bus event and delivers matching topics only", async () => {
    const bus = fakeBus();
    const handler = vi.fn();
    const stop = onSkyEvent("chat", handler, { listen: bus.listen });
    expect(bus.names).toEqual([SKY_EVENT]);
    await bus.ready();

    bus.emit({ topic: "chat.title.changed", payload: { id: "c1" }, ts: 5 });
    bus.emit({ topic: "pull.done", payload: null, ts: 6 });
    bus.emit({ topic: "chatter.x", payload: null, ts: 7 });
    bus.emit({ bogus: true });
    expect(handler).toHaveBeenCalledTimes(1);
    expect(handler).toHaveBeenCalledWith({ topic: "chat.title.changed", payload: { id: "c1" }, ts: 5 });

    stop();
    expect(bus.unlistenCalls()).toBe(1);
    expect(bus.registered()).toBe(0);
    stop();
    expect(bus.unlistenCalls()).toBe(1);
  });

  it("unsubscribing before registration finishes still removes the listener", async () => {
    const bus = fakeBus();
    const handler = vi.fn();
    const stop = onSkyEvent("*", handler, { listen: bus.listen });
    stop();
    await bus.ready();
    expect(bus.unlistenCalls()).toBe(1);
    expect(bus.registered()).toBe(0);
    bus.emit({ topic: "stop.requested", payload: null, ts: 1 });
    expect(handler).not.toHaveBeenCalled();
  });

  it("reports a failed registration", async () => {
    const bus = fakeBus();
    const handler = vi.fn();
    const onError = vi.fn();
    const stop = onSkyEvent("voice", handler, { listen: bus.listen, onError });
    await bus.fail(new Error("not in Tauri"));
    expect(onError).toHaveBeenCalledWith(new Error("not in Tauri"));
    stop();
    expect(bus.unlistenCalls()).toBe(0);
  });

  it("rejects malformed patterns", () => {
    const bus = fakeBus();
    expect(() => onSkyEvent("chat.", vi.fn(), { listen: bus.listen })).toThrow(
      /invalid event topic pattern/,
    );
    expect(bus.names).toEqual([]);
  });
});
