import { describe, expect, expectTypeOf, it } from "vitest";
import type {
  ChatEvent,
  ChatMessage,
  ChatRequest,
  ProviderChatEvent,
  ResponseFormat,
  Role,
  ToolCall,
} from "./types";

// The JSON literals below are the shapes the Rust tests in crates/sky-providers (types.rs and
// tests/tool_calls_http.rs) produce or accept, so a drift between the two mirrors fails here.

describe("ADR 0010 wire types", () => {
  it("keeps the plain message shape unchanged", () => {
    const plain = { role: "user", content: "hi" } satisfies ChatMessage;
    expect(Object.keys(plain)).toEqual(["role", "content"]);
    expectTypeOf<Role>().toEqualTypeOf<"system" | "user" | "assistant" | "tool">();
  });

  it("describes a tool turn as Rust serializes it", () => {
    const request = {
      model: "m",
      messages: [
        { role: "user", content: "Weather in Oslo?" },
        {
          role: "assistant",
          content: "",
          toolCalls: [{ id: "a", name: "get_weather", arguments: { city: "Oslo" } }],
        },
        { role: "tool", content: "no", toolCallId: "a", toolError: true },
        { role: "user", content: "thanks" },
      ],
      tools: [
        {
          name: "get_weather",
          description: "Weather of a city.",
          parameters: { type: "object", properties: { city: { type: "string" } } },
        },
      ],
      responseFormat: { type: "jsonSchema", name: "n", schema: {}, strict: true },
    } satisfies ChatRequest;
    expect(request.messages[2]).toEqual({ role: "tool", content: "no", toolCallId: "a", toolError: true });
  });

  it("accepts audio, unparsed arguments and both response formats", () => {
    const withAudio = {
      role: "user",
      content: "x",
      audio: [{ mimeType: "audio/ogg", data: "T2dnUw==" }],
    } satisfies ChatMessage;
    const unparsed = { id: "c", name: "f", arguments: "{oops" } satisfies ToolCall;
    const formats = [{ type: "json" }, { type: "jsonSchema", name: "n", schema: { type: "object" } }] satisfies ResponseFormat[];
    expect(withAudio.audio[0]?.mimeType).toBe("audio/ogg");
    expect(typeof unparsed.arguments).toBe("string");
    expect(formats.map((f) => f.type)).toEqual(["json", "jsonSchema"]);
  });

  it("narrows the toolCall event by its type tag", () => {
    const events: ProviderChatEvent[] = [
      { type: "delta", content: "Checking." },
      { type: "toolCall", id: "c1", name: "get_weather", arguments: { city: "Oslo" } },
      { type: "done", finishReason: "tool_calls", usage: null },
    ];
    const calls = events.flatMap((e) => (e.type === "toolCall" ? [e] : []));
    expect(calls.map((c) => [c.id, c.name, c.arguments])).toEqual([["c1", "get_weather", { city: "Oslo" }]]);
    expectTypeOf<(typeof calls)[number]["arguments"]>().toEqualTypeOf<Record<string, unknown> | string>();
    // The UI's own event type does not include tool calls yet.
    expectTypeOf<Extract<ChatEvent, { type: "toolCall" }>>().toBeNever();
  });
});
