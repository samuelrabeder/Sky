import { describe, expect, it } from "vitest";
import { chatsOf, chatSystemPrompt, matchingProjects, sortProjects } from "./projects";
import type { ConversationSummary, Project } from "./types";

const project = (name: string, extra: Partial<Project> = {}): Project => ({
  id: name,
  name,
  instructions: "",
  folder: null,
  createdAt: 0,
  updatedAt: 0,
  ...extra,
});

describe("chatSystemPrompt", () => {
  const garden = project("Garden", { instructions: " Answer as a gardener. ", folder: "/home/me/garden" });

  it("is the general prompt without a project", () => {
    expect(chatSystemPrompt(" Be brief. ", null, true)).toBe("Be brief.");
    expect(chatSystemPrompt("  ", null, true)).toBe("");
  });
  it("adds the instructions, and the folder only while tools are offered", () => {
    expect(chatSystemPrompt("Be brief.", garden, false)).toBe("Be brief.\n\nAnswer as a gardener.");
    expect(chatSystemPrompt("", garden, true)).toBe(
      "Answer as a gardener.\n\nThe user keeps the files of this project in this folder: /home/me/garden",
    );
  });
  it("adds nothing for an empty project", () => {
    expect(chatSystemPrompt("Be brief.", project("Empty"), true)).toBe("Be brief.");
  });
});

describe("project lists", () => {
  it("sorts by name without regard to case", () => {
    expect(sortProjects([project("beta"), project("Zeta"), project("Alpha")]).map((p) => p.name)).toEqual(["Alpha", "beta", "Zeta"]);
  });
  it("finds projects by every word of the search", () => {
    const list = [project("Garden plans"), project("House plans")];
    expect(matchingProjects(list, "PLANS gar").map((p) => p.name)).toEqual(["Garden plans"]);
    expect(matchingProjects(list, "plans")).toHaveLength(2);
    expect(matchingProjects(list, "  ")).toEqual([]);
  });
  it("lists a project's chats, newest first", () => {
    const chat = (id: string, projectId: string | null, updatedAt: number) => ({ id, projectId, updatedAt }) as ConversationSummary;
    const list = [chat("a", "p", 1), chat("b", null, 5), chat("c", "p", 3)];
    expect(chatsOf(list, "p").map((c) => c.id)).toEqual(["c", "a"]);
  });
});
