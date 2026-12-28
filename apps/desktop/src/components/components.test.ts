import { createElement, type ComponentProps } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { catalogs, I18nProvider } from "../i18n";
import type { AppSettings, ConversationSummary, Project } from "../lib/types";
import { AddProviderForm } from "./AddProviderForm";
import { Composer } from "./Composer";
import { HeldBanner } from "./ComposerNotices";
import { ContextMeter } from "./ContextMeter";
import { GeneralSection } from "./GeneralSection";
import { HistoryPanel, resultCountText, SearchResults } from "./HistoryPanel";
import { MessageList } from "./MessageList";
import { ResourcesSection } from "./ResourcesSection";
import type { Turn } from "../lib/conversation";

const noop = () => undefined;
const composer = (
  editing: { id: string; text: string } | null,
  extra: Partial<ComponentProps<typeof Composer>> = {},
) =>
  renderToStaticMarkup(
    createElement(Composer, {
      disabled: false,
      busy: false,
      placeholder: "Message",
      onSend: () => true,
      onStop: noop,
        onQueue: () => true,
      editing: editing && { ...editing, files: [], images: [] },
      onCancelEdit: noop,
      focusNonce: 0,
      onInput: noop,
      vision: null,
      imageWarning: null,
      baseTokens: 0,
      contextWindow: null,
      pause: null,
      ...extra,
    }),
  );

describe("Composer", () => {
  it("shows no edit bar normally", () => {
    const html = composer(null);
    expect(html).not.toContain("Editing last message");
  });
  it("shows the edit bar with Cancel and the edited text while editing", () => {
    const html = composer({ id: "u1", text: "Original question" });
    expect(html).toContain("Editing last message");
    expect(html).toContain("Cancel");
    expect(html).toContain("Esc cancels");
    expect(html).toContain("Original question");
  });
});

const settings: AppSettings = {
  theme: "system",
  language: "system",
  hotkey: "CommandOrControl+Shift+Space",
  autostart: false,
  alwaysOnTop: false,
  defaultChatModel: null,
  firstRunCompleted: true,
  systemPrompt: "Be brief.",
  autoCompress: true,
  tools: { enabled: false },
  resources: { profile: "balanced", ramBudgetMib: null, vramBudgetMib: null, idleUnloadSecs: null },
  voice: { enabled: false, pttHotkey: "Control+Space", autoSend: false, language: "auto" },
};
const general = (keptDraft: string | null) =>
  renderToStaticMarkup(
    createElement(GeneralSection, {
      providers: [],
      settings,
      settingsError: null,
      info: null,
      systemPromptDraft: keptDraft,
      onSystemPromptDraft: noop,
      onSave: () => Promise.resolve(settings),
      onReset: () => Promise.resolve(settings),
    }),
  );

describe("system prompt field", () => {
  it("shows the stored prompt without an error", () => {
    const html = general(null);
    expect(html).toContain("Be brief.");
    expect(html).not.toContain("not saved");
    expect(html).not.toContain('role="alert"');
  });
  it("shows a kept invalid draft with its error when Settings reopens", () => {
    const html = general("bad\u0007prompt");
    expect(html).toContain("bad\u0007prompt");
    expect(html).toContain('role="alert"');
    expect(html).toContain("U+0007");
    expect(html).toContain("not saved");
    expect(html).toContain('aria-invalid="true"');
  });
  it("shows an over-long kept draft as too long", () => {
    expect(general("a".repeat(8001))).toContain("too long");
  });
});

describe("plain HTTP warning in the add form", () => {
  const preset = (defaultBaseUrl: string | null) => ({
    preset: "custom" as const,
    name: "Custom",
    kind: "remote" as const,
    defaultBaseUrl,
    requiresApiKey: false,
  });
  const form = (defaultBaseUrl: string | null) =>
    renderToStaticMarkup(
      createElement(AddProviderForm, { presets: [preset(defaultBaseUrl)], onSubmit: () => Promise.resolve(), onCancel: noop }),
    );
  it("names the host when the entered URL is plain http to another machine", () => {
    expect(form("http://10.0.0.5:8080/v1")).toContain("Not encrypted: traffic to 10.0.0.5:8080 is sent over plain HTTP");
  });
  it("is absent for https, loopback http and an empty URL", () => {
    expect(form("https://api.example.com/v1")).not.toContain("Not encrypted");
    expect(form("http://localhost:11434")).not.toContain("Not encrypted");
    expect(form(null)).not.toContain("Not encrypted");
  });
});

describe("Composer (ADR 0007)", () => {
  it("has an attach button and a hidden multi-file input", () => {
    const html = composer(null);
    expect(html).toContain('aria-label="Attach files"');
    expect(html).toMatch(/<input[^>]*type="file"[^>]*multiple/);
    expect(html).toMatch(/<input[^>]*type="file"[^>]*tabindex="-1"/);
  });
  it("shows the context meter above the composer with the draft's estimate", () => {
    const html = composer(null, { baseTokens: 3100, contextWindow: 8000 });
    expect(html).toContain("≈ 3.1k / 8k");
    expect(html.indexOf("Context")).toBeLessThan(html.indexOf("<textarea"));
  });
  it("shows only the estimate when the window is unknown", () => {
    const html = composer(null, { baseTokens: 500, contextWindow: null });
    expect(html).toContain("≈ 500");
    expect(html).not.toContain("role=\"meter\"");
  });
  it("shows Stop, and Pause when streaming, and says so when paused", () => {
    const streaming = composer(null, { busy: true, pause: { paused: false, onToggle: noop } });
    expect(streaming).toContain('aria-label="Stop"');
    expect(streaming).toContain('aria-label="Pause showing the reply"');
    expect(streaming).toContain('aria-pressed="false"');
    expect(streaming).not.toContain("Paused —");
    const paused = composer(null, { busy: true, pause: { paused: true, onToggle: noop } });
    // A toggle keeps its name; its state is aria-pressed.
    expect(paused).toContain('aria-label="Pause showing the reply"');
    expect(paused).toContain('aria-pressed="true"');
    expect(paused).toContain("Paused — the model is still writing");
    expect(paused).toContain('aria-label="Stop"');
  });
  it("shows no Pause button without a streaming reply (e.g. while summarising)", () => {
    expect(composer(null, { busy: true, pause: null })).not.toContain("Pause showing");
  });
});

describe("ContextMeter", () => {
  const meter = (estimate: number, window: number | null) =>
    renderToStaticMarkup(createElement(ContextMeter, { estimate, contextWindow: window }));
  it("is a labelled meter with the percentage as its value", () => {
    const html = meter(4000, 8000);
    expect(html).toContain('role="meter"');
    expect(html).toContain('aria-valuenow="50"');
    expect(html).toContain("≈ 4k / 8k");
    expect(html).not.toContain("Filling up");
  });
  it("warns from 70 % and at 90 %", () => {
    expect(meter(5600, 8000)).toContain("Filling up");
    expect(meter(5600, 8000)).toContain("text-warn");
    expect(meter(7300, 8000)).toContain("Almost full");
    expect(meter(7300, 8000)).toContain("text-danger");
  });
});

const user = (id: string, content: string, extra: Partial<Turn> = {}): Turn => ({
  id,
  role: "user",
  content,
  status: "done",
  ...extra,
});
const reply = (id: string, content: string, extra: Partial<Turn> = {}): Turn => ({
  id,
  role: "assistant",
  content,
  status: "done",
  ...extra,
});
const list = (turns: Turn[], extra: Partial<ComponentProps<typeof MessageList>> = {}) =>
  renderToStaticMarkup(
    createElement(MessageList, {
      turns,
      onOpenUsage: () => undefined,
      busy: false,
      canRegenerate: true,
      editingId: null,
      onRegenerate: noop,
      onEdit: noop,
      onNewChat: noop,
      summary: null,
      summarising: false,
      ...extra,
    }),
  );

describe("MessageList (ADR 0007)", () => {
  it("shows prompt tokens, completion tokens and speed under a reply", () => {
    const html = list([user("u", "hi"), reply("a", "yo", { promptTokens: 12, completionTokens: 5, tokensPerSecond: 20.04 })]);
    expect(html).toContain("12 prompt · 5 completion · 20.0 tok/s");
  });
  it("shows only what was reported, and nothing for a reply without usage", () => {
    expect(list([user("u", "hi"), reply("a", "yo", { completionTokens: 5 })])).toContain("5 completion");
    expect(list([user("u", "hi"), reply("a", "yo")])).not.toContain("prompt");
    // No empty usage line either.
    expect(list([user("u", "hi"), reply("a", "yo")])).not.toMatch(/<span class="text-\[11px\][^"]*"><\/span>/);
  });
  it("shows attached files and images with the typed text, not the inlined content", () => {
    const html = list([
      user("u", "Explain\n\nFile: a.txt\n```txt\nSECRET BODY\n```", {
        attachments: {
          shown: "Explain",
          files: [{ name: "a.txt", text: "SECRET BODY" }],
          images: [{ name: "p.png", mimeType: "image/png", data: "QUJD" }],
        },
      }),
      reply("a", "ok"),
    ]);
    expect(html).toContain("Explain");
    expect(html).not.toContain("SECRET BODY");
    expect(html).toContain(">a.txt<");
    expect(html).toContain('src="data:image/png;base64,QUJD"');
    expect(html).toContain('alt="p.png"');
    expect(html).not.toContain("blob:");
  });
  it("shows a collapsible summary note after the turn it covers", () => {
    const html = list([user("u1", "q"), reply("a1", "a"), user("u2", "q2"), reply("a2", "a2")], {
      summary: { text: "The user asked about sorting.", afterTurnId: "a1" },
    });
    expect(html).toContain("Earlier messages were summarised");
    expect(html).toContain("The user asked about sorting.");
    expect(html).toContain("<details");
    expect(html.indexOf("Earlier messages were summarised")).toBeGreaterThan(html.indexOf(">q<"));
    expect(html.indexOf("Earlier messages were summarised")).toBeLessThan(html.indexOf(">q2<"));
  });
  it("shows no summary note without a summary or when its turn is gone", () => {
    expect(list([user("u", "q"), reply("a", "a")])).not.toContain("summarised");
    expect(list([user("u", "q"), reply("a", "a")], { summary: { text: "s", afterTurnId: "gone" } })).not.toContain(
      "summarised",
    );
  });
  it("says so while the reply waits for the summary", () => {
    const waiting = reply("a", "", { status: "streaming" });
    expect(list([user("u", "q"), waiting], { summarising: true })).toContain("Summarising earlier messages…");
    expect(list([user("u", "q"), waiting], { summarising: false })).toContain("Thinking…");
  });
});

describe("Long chats setting (ADR 0007)", () => {
  const toggle = (value: boolean) => {
    const html = renderToStaticMarkup(
      createElement(GeneralSection, {
        providers: [],
        settings: { ...settings, autoCompress: value },
        settingsError: null,
        info: null,
        systemPromptDraft: null,
        onSystemPromptDraft: noop,
        onSave: () => Promise.resolve(settings),
        onReset: () => Promise.resolve(settings),
      }),
    );
    // The switch is the <input role="switch"> inside the label that holds this text.
    return /<label[^>]*><input[^>]*role="switch"([^>]*)\/>Summarise earlier messages when the context fills up<\/label>/.exec(html)?.[1];
  };
  it("is a labelled switch that follows the setting", () => {
    expect(toggle(true)).toContain("checked");
    expect(toggle(false)).toBeDefined();
    expect(toggle(false)).not.toContain("checked");
  });
});

describe("Language setting (V6-2)", () => {
  const render = (lang: "en" | "de", language: AppSettings["language"]) =>
    renderToStaticMarkup(
      createElement(
        I18nProvider,
        { lang },
        createElement(GeneralSection, {
          providers: [],
          settings: { ...settings, language },
          settingsError: null,
          info: null,
          systemPromptDraft: null,
          onSystemPromptDraft: noop,
          onSave: () => Promise.resolve(settings),
          onReset: () => Promise.resolve(settings),
        }),
      ),
    );
  /** [tag, value, tag] per language radio, in document order (attribute order is React's). */
  const radios = (html: string) =>
    [...(html.slice(html.search(/>(Language|Sprache)<\/legend>/)).split("</fieldset>")[0]?.matchAll(/<input type="radio"[^>]*\/>/g) ?? [])]
      .map((m) => [m[0], /value="(system|en|de)"/.exec(m[0])?.[1], m[0]] as const)
      .filter((m) => m[1] !== undefined);
  it("offers System, English and Deutsch with the stored choice checked", () => {
    const html = render("en", "de");
    expect(html).toContain("<legend");
    expect(html).toContain(">Language</legend>");
    const found = radios(html);
    expect(found.map((m) => m[1])).toEqual(["system", "en", "de"]);
    expect(found.find((m) => m[1] === "de")?.[2]).toContain("checked");
    expect(found.find((m) => m[1] === "en")?.[2]).not.toContain("checked");
    expect(html).toContain('<span lang="en">English</span>');
    expect(html).toContain('<span lang="de">Deutsch</span>');
  });
  it("translates the group but keeps the language names in their own language", () => {
    const html = render("de", "system");
    expect(html).toContain(">Sprache</legend>");
    expect(html).toContain(">Erscheinungsbild</legend>");
    expect(html).toContain('<span lang="en">English</span>');
    expect(html).toContain('<span lang="de">Deutsch</span>');
    expect(html).not.toContain(">Language</legend>");
    expect(radios(html).find((m) => m[1] === "system")?.[2]).toContain("checked");
  });
});

describe("MessageList (chapter 07 part 3)", () => {
  it("shows an accessible version switcher on turns with siblings", () => {
    const branches = new Map([
      ["u", { position: 2, count: 3, previousId: "u0", nextId: "u2" }],
      ["a", { position: 1, count: 2, previousId: null, nextId: "a9" }],
    ]);
    const html = list([user("u", "q"), reply("a", "r")], { branches, onSelectBranch: noop });
    expect(html).toContain('aria-label="Message versions"');
    expect(html).toContain('aria-label="Reply versions"');
    expect(html).toContain('aria-label="Previous version of this message"');
    expect(html).toContain('<span class="sr-only">Version </span>2<span aria-hidden="true">/</span><span class="sr-only"> of </span>3');
    // The first reply version has no previous one.
    expect(html).toMatch(/aria-label="Previous version of this reply" title="Previous version" disabled=""/);
  });
  it("shows no switcher without other versions, and disables it while a reply streams", () => {
    expect(list([user("u", "q"), reply("a", "r")])).not.toContain("versions");
    const branches = new Map([["a", { position: 1, count: 2, previousId: null, nextId: "b" }]]);
    const html = list([user("u", "q"), reply("a", "r")], { branches, busy: true, onSelectBranch: noop });
    expect(html).toMatch(/aria-label="Next version of this reply" title="Wait for the reply to finish" disabled=""/);
  });
  it("marks a reply cut off by a crash as interrupted, with Regenerate", () => {
    const html = list([user("u", "q"), reply("a", "partial", { status: "interrupted" })]);
    expect(html).toContain("Interrupted");
    expect(html).toContain("Regenerate");
    expect(html).toContain("partial");
  });
});

describe("HistoryPanel", () => {
  const conversation = (id: string, title: string, extra: Partial<ConversationSummary> = {}): ConversationSummary => ({
    id,
    title,
    titleSource: "auto",
    providerId: null,
    model: null,
    pinned: false,
    messageCount: 2,
    projectId: null,
    createdAt: 0,
    updatedAt: 0,
    ...extra,
  });
  const panel = (extra: Partial<ComponentProps<typeof HistoryPanel>> = {}) =>
    renderToStaticMarkup(
      createElement(HistoryPanel, {
        conversations: [conversation("a", "Older", { updatedAt: 1 }), conversation("b", "Pinned one", { pinned: true }), conversation("c", "")],
        listError: null,
        storeError: null,
        currentConversationId: "a",
        streaming: new Set(["c"]),
        memoryChats: [{ key: "t", title: "Scratch", temporary: true, streaming: false }],
        onClose: noop,
        onOpen: noop,
        onOpenSession: noop,
        onDiscardSession: noop,
        onNewChat: noop,
        onRename: () => Promise.resolve(),
        onPin: () => Promise.resolve(),
        onDelete: () => Promise.resolve(),
        changedTasks: 0,
        onDeleteAll: () => Promise.resolve({ deleted: 0, copiesDeleted: 0, snapshotsCleaned: 0, residue: null }),
        onExport: () => Promise.resolve(null),
        onSearch: () => Promise.resolve([]),
        projects: [],
        projectsError: null,
        onNewChatIn: noop,
        onMove: () => Promise.resolve(),
        onCreateProject: (input) => Promise.resolve({ ...input, id: "new", createdAt: 0, updatedAt: 0 }),
        onUpdateProject: () => Promise.resolve(),
        onDeleteProject: () => Promise.resolve(),
        onPickFolder: () => Promise.resolve(null),
        onRetry: noop,
        ...extra,
      }),
    );

  it("is a modal dialog with new chat buttons and a search box", () => {
    const html = panel();
    expect(html).toContain('role="dialog"');
    expect(html).toContain('aria-modal="true"');
    expect(html).toContain("New chat");
    expect(html).toContain("New temporary chat");
    expect(html).toContain('aria-label="Search chats"');
    expect(html).toContain('maxLength="500"');
  });
  it("lists memory-only chats, then pinned chats, then the rest, and marks the current and replying ones", () => {
    const html = panel();
    expect(html.indexOf("Not saved")).toBeLessThan(html.indexOf("Pinned one"));
    expect(html.indexOf("Pinned one")).toBeLessThan(html.indexOf("Older"));
    expect(html).toContain("Temporary");
    expect(html).toMatch(/aria-current="true"[^>]*>(<[^>]+>)*Older/);
    expect(html).toContain("New chat<span class=\"sr-only\"> (replying)</span>");
    expect(html).toContain('aria-label="Actions for Older"');
  });
  it("lists chats under their project, open for the shown chat, and not again among the rest", () => {
    const project = (id: string, name: string): Project => ({ id, name, instructions: "", folder: null, createdAt: 0, updatedAt: 0 });
    const conversations = [
      conversation("a", "Shown", { projectId: "p1" }),
      conversation("b", "Hidden", { projectId: "p2" }),
      conversation("c", "Loose"),
      conversation("d", "Lost", { projectId: "gone" }),
    ];
    const html = panel({ conversations, projects: [project("p1", "Garden"), project("p2", "House")] });
    expect(html.match(/Actions for Shown/g)).toHaveLength(1);
    expect(html).not.toContain("Actions for Hidden");
    expect(html.indexOf("Garden")).toBeLessThan(html.indexOf("Actions for Shown"));
    expect(html.indexOf("House")).toBeLessThan(html.indexOf("Actions for Loose"));
    // A chat whose project is not in the list is still reachable.
    expect(html).toContain("Actions for Lost");
    expect(html).toContain('aria-label="New chat in Garden"');
    // While projects cannot be read, every chat is listed and the reason is shown.
    const failed = panel({ conversations, projects: null, projectsError: "disk busy" });
    expect(failed).toContain("Projects could not be listed: disk busy");
    expect(failed).toContain("Actions for Hidden");
    expect(failed).not.toContain("New project");
  });
  it("offers to discard memory-only chats that are not replying", () => {
    expect(panel()).toContain('aria-label="Discard Scratch"');
    const html = panel({ memoryChats: [{ key: "t", title: "Busy", temporary: false, streaming: true }] });
    expect(html).toContain("Not saved");
    expect(html).not.toContain("Discard");
  });
  it("offers Delete all chats only with saved chats, locked while a reply runs", () => {
    expect(panel()).toMatch(/<button[^>]*disabled=""[^>]*title="Stop the running replies first"[^>]*>Delete all chats…/);
    expect(panel({ streaming: new Set() })).toMatch(/<button(?![^>]*disabled="")[^>]*>Delete all chats…/);
    expect(panel({ conversations: [] })).not.toContain("Delete all chats");
    expect(panel({ storeError: "read-only", conversations: null })).not.toContain("Delete all chats");
  });
  it("counts search results for screen readers", () => {
    const en = catalogs.en.history;
    expect(resultCountText({ hits: [] }, en)).toBe("No matching chats.");
    expect(resultCountText({ hits: [1] }, en)).toBe("1 result.");
    expect(resultCountText({ hits: [1, 2, 3] }, en)).toBe("3 results.");
    expect(resultCountText({ error: "x" }, en)).toBe("Search failed.");
    expect(resultCountText({ hits: [1, 2] }, catalogs.de.history)).toBe("2 Treffer.");
    expect(panel()).toContain('role="status" aria-live="polite" class="sr-only"');
  });
  it("says when chats are not being saved, with a retry", () => {
    const html = panel({ storeError: "Chats cannot be saved right now: read-only.", conversations: null });
    expect(html).toContain('role="alert"');
    expect(html).toContain("Chats are not being saved");
    expect(html).toContain("Try again");
    expect(html).toContain('aria-label="Search chats" disabled=""');
  });
  it("shows search snippets with marked matches as text, never as HTML", () => {
    const html = renderToStaticMarkup(
      createElement(SearchResults, {
        results: {
          hits: [{ conversationId: "a", title: "T", messageId: "m", snippet: "x <img src=y> \u0001rust\u0002 z", updatedAt: 0 }],
        },
        currentConversationId: null,
        onOpen: noop,
      }),
    );
    expect(html).toContain("&lt;img src=y&gt;");
    expect(html).not.toContain("<img");
    expect(html).toMatch(/<mark[^>]*>rust<\/mark>/);
    expect(html).not.toContain("\u0001");
  });
});

describe("German UI (V6-2)", () => {
  it("renders the chat list and the composer in German inside the provider", () => {
    const html = renderToStaticMarkup(
      createElement(I18nProvider, {
        lang: "de",
        children: createElement(SearchResults, { results: { hits: [] }, currentConversationId: null, onOpen: noop }),
      }),
    );
    expect(html).toContain("Keine passenden Chats.");
    const meter = renderToStaticMarkup(
      createElement(I18nProvider, { lang: "de", children: createElement(ContextMeter, { estimate: 950, contextWindow: 1000 }) }),
    );
    expect(meter).toContain('aria-label="Nutzung des Kontextfensters"');
    expect(meter).toContain("Fast voll");
  });
});

describe("HeldBanner", () => {
  it("asks before continuing with the chat's provider, offering a new chat instead", () => {
    const html = renderToStaticMarkup(
      createElement(HeldBanner, {
        text: "This chat was held with Cloud (api.example.com). Continue there?",
        providerName: "Cloud",
        onContinue: noop,
        onNewChat: noop,
      }),
    );
    expect(html).toContain('role="status"');
    expect(html).toContain("This chat was held with Cloud (api.example.com). Continue there?");
    expect(html).toContain(">Continue with Cloud</button>");
    expect(html).toContain(">Start new chat</button>");
  });
});

describe("ResourcesSection", () => {
  const render = (resources: AppSettings["resources"]) =>
    renderToStaticMarkup(
      createElement(ResourcesSection, {
        settings: { ...settings, resources },
        settingsError: null,
        onSave: () => Promise.resolve(settings),
      }),
    );

  it("offers the four profiles and marks the stored one", () => {
    const html = render(settings.resources);
    for (const label of ["Eco", "Balanced", "Performance", "Custom"]) expect(html).toContain(label);
    expect(html).toContain(`checked="" value="balanced"`);
    expect(html).not.toContain("Custom budgets");
    expect(html).toContain("not hard caps");
  });

  it("shows the budget form with the stored values for the custom profile", () => {
    const html = render({ profile: "custom", ramBudgetMib: 4096, vramBudgetMib: null, idleUnloadSecs: 0 });
    expect(html).toContain("Custom budgets");
    expect(html).toContain('value="4096"');
    expect(html).toContain('value="0"');
  });

  it("explains missing settings instead of showing controls", () => {
    const html = renderToStaticMarkup(
      createElement(ResourcesSection, { settings: null, settingsError: "locked", onSave: () => Promise.resolve(settings) }),
    );
    expect(html).toContain("Settings are not available: locked");
  });
});
