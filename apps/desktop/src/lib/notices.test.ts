import { describe, expect, it } from "vitest";
import {
  contextNotice,
  humanizeKind,
  imagesOmittedNotice,
  heldNotice,
  providerConflictNotice,
  redactionNotice,
  tooLongNotice,
  unsavedNotice,
} from "./notices";

describe("redactionNotice", () => {
  it("names the count and the kinds", () => {
    expect(redactionNotice(3, ["apiKey", "cardNumber"])).toBe(
      "3 values were removed before sending (API key, card number)",
    );
  });
  it("uses the singular and de-duplicates kinds", () => {
    expect(redactionNotice(1, ["password", "password"])).toBe("1 value was removed before sending (password)");
  });
  it("shows an unknown kind as sent and copes with none", () => {
    expect(redactionNotice(2, ["privateKey", "somethingNew"])).toBe(
      "2 values were removed before sending (private key, something new)",
    );
    expect(redactionNotice(2, [])).toBe("2 values were removed before sending");
  });
  it("humanises camelCase kinds the UI does not know", () => {
    expect(redactionNotice(3, ["bearerToken", "jwt", "urlPassword"])).toBe(
      "3 values were removed before sending (bearer token, jwt, url password)",
    );
    expect(humanizeKind("awsSecretAccessKey2")).toBe("aws secret access key2");
  });
});

describe("contextNotice", () => {
  it("says how many earlier messages were not sent", () => {
    expect(contextNotice(4)).toBe("4 earlier messages were not sent (context estimate)");
    expect(contextNotice(1)).toBe("1 earlier message was not sent (context estimate)");
  });
});

describe("tooLongNotice", () => {
  it("says how far over the estimate the request is", () => {
    const text = tooLongNotice({ ok: false, estimate: 904, budget: 800, overBy: 104 });
    expect(text).toContain("104 tokens over");
    expect(text).toContain("800");
    expect(text).toContain("estimate");
  });
});

describe("imagesOmittedNotice", () => {
  it("says how many earlier images were not sent and why", () => {
    expect(imagesOmittedNotice(1)).toBe("1 image from earlier messages was not sent: this model has no vision");
    expect(imagesOmittedNotice(3)).toBe("3 images from earlier messages were not sent: this model has no vision");
  });
});

describe("chapter 07 part 3 notices", () => {
  it("explains an unsaved chat without doubling the period", () => {
    expect(unsavedNotice("Chats cannot be saved right now: the chat store is read-only.")).toBe(
      "Chats cannot be saved right now: the chat store is read-only. This chat is kept in memory only until Sky closes.",
    );
    expect(unsavedNotice(" ")).toBe("This chat could not be saved. This chat is kept in memory only until Sky closes.");
  });
  it("names both providers and hosts of a conflict", () => {
    expect(providerConflictNotice({ name: "Ollama", host: "127.0.0.1:11434" }, { name: "Cloud", host: "api.example.com" })).toBe(
      "This chat was held with Ollama (127.0.0.1:11434). Its messages are not sent to Cloud (api.example.com) without your approval: continue with Ollama, or start a new chat.",
    );
    expect(providerConflictNotice(null, { name: "Cloud", host: null })).toBe(
      "This chat was held with a provider that no longer exists. Start a new chat to send messages to Cloud.",
    );
  });
  it("asks whether to continue with the chat's provider, naming a changed host", () => {
    expect(heldNotice("Cloud", "api.example.com", "api.example.com")).toBe(
      "This chat was held with Cloud (api.example.com). Continue there?",
    );
    expect(heldNotice("LAN", "10.0.0.2:11434", "10.0.0.9:11434")).toBe(
      "This chat was held with LAN (10.0.0.2:11434). LAN now sends to 10.0.0.9:11434. Continue there?",
    );
    expect(heldNotice("Cloud", null, "api.example.com")).toBe(
      "This chat was held with Cloud. Cloud sends to api.example.com. Continue there?",
    );
    expect(heldNotice("Cloud", null, null)).toBe("This chat was held with Cloud. Continue there?");
  });
});
