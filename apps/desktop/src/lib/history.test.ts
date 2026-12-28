import { describe, expect, it } from "vitest";
import {
  deleteAllNotice,
  displayTitle,
  groupConversations,
  replaceSummary,
  searchQuery,
  SEARCH_MAX_CHARS,
  snippetParts,
  storeWideError,
} from "./history";
import type { ConversationSummary } from "./types";
import { catalogs } from "../i18n/catalog";

const en = catalogs.en.history;
const de = catalogs.de.history;

const conv = (id: string, updatedAt: number, pinned = false): ConversationSummary => ({
  id,
  title: id,
  titleSource: "auto",
  providerId: null,
  model: null,
  pinned,
  messageCount: 2,
  createdAt: 0,
  updatedAt,
  projectId: null,
});

describe("history panel helpers", () => {
  it("puts pinned chats first, each group newest first", () => {
    const { pinned, recent } = groupConversations([conv("a", 1), conv("b", 3, true), conv("c", 2), conv("d", 0, true)]);
    expect(pinned.map((c) => c.id)).toEqual(["b", "d"]);
    expect(recent.map((c) => c.id)).toEqual(["c", "a"]);
  });

  it("replaces a summary after rename or pin", () => {
    const next = { ...conv("a", 1), title: "Renamed" };
    expect(replaceSummary([conv("a", 1), conv("b", 2)], next)[0]?.title).toBe("Renamed");
  });

  it("trims queries, skips empty ones and limits the length", () => {
    expect(searchQuery("   ")).toBeNull();
    expect(searchQuery("  rust  ")).toBe("rust");
    expect(Array.from(searchQuery("x".repeat(900)) ?? "").length).toBe(SEARCH_MAX_CHARS);
  });

  it("names untitled chats", () => {
    expect(displayTitle("  ", en)).toBe("New chat");
    expect(displayTitle("Trip", en)).toBe("Trip");
  });
});

describe("snippetParts", () => {
  it("marks the delimited matches", () => {
    expect(snippetParts("a \u0001rust\u0002 b \u0001lang\u0002")).toEqual([
      { text: "a ", mark: false },
      { text: "rust", mark: true },
      { text: " b ", mark: false },
      { text: "lang", mark: true },
    ]);
  });

  it("keeps HTML as plain text", () => {
    expect(snippetParts("<img src=x onerror=alert(1)> \u0001<b>\u0002")).toEqual([
      { text: "<img src=x onerror=alert(1)> ", mark: false },
      { text: "<b>", mark: true },
    ]);
  });

  it("tolerates unbalanced and stray markers", () => {
    expect(snippetParts("x \u0001open")).toEqual([
      { text: "x ", mark: false },
      { text: "open", mark: true },
    ]);
    expect(snippetParts("\u0002stray\u0001\u0002 end")).toEqual([{ text: "stray end", mark: false }]);
    expect(snippetParts("")).toEqual([]);
  });
});

describe("storeWideError (M1)", () => {
  it("treats only a read-only or failing database as store-wide", () => {
    expect(storeWideError({ code: "storeReadOnly", message: "x" })).toBe(true);
    expect(storeWideError({ code: "ioError", message: "disk" })).toBe(true);
    expect(storeWideError({ code: "invalidRequest", message: "limit" })).toBe(false);
    expect(storeWideError(new Error("ipc"))).toBe(false);
    expect(storeWideError("timeout")).toBe(false);
  });
});

describe("deleteAllNotice", () => {
  const report = { deleted: 3, copiesDeleted: 0, snapshotsCleaned: 0, residue: null };
  it("names the chats and the cleaned copies", () => {
    expect(deleteAllNotice(report, en)).toEqual({ text: "Deleted 3 chats.", error: false });
    expect(deleteAllNotice({ ...report, deleted: 1, copiesDeleted: 1 }, en)).toEqual({
      text: "Deleted 1 chat and cleaned 1 backup copy.",
      error: false,
    });
    expect(deleteAllNotice({ ...report, copiesDeleted: 2, snapshotsCleaned: 1 }, en).text).toBe(
      "Deleted 3 chats and cleaned 3 backup copies.",
    );
  });
  it("is an error when a copy could not be cleaned", () => {
    const notice = deleteAllNotice({ ...report, residue: "update snapshots: denied" }, en);
    expect(notice.error).toBe(true);
    expect(notice.text).toContain("history may remain there (update snapshots: denied)");
  });
  it("speaks German", () => {
    expect(deleteAllNotice({ ...report, deleted: 1, copiesDeleted: 2 }, de).text).toBe(
      "1 Chat gelöscht und 2 Sicherungskopien bereinigt.",
    );
    expect(displayTitle("", de)).toBe("Neuer Chat");
  });
});
