import { describe, expect, it } from "vitest";
import { emptyServer, readConfig, toServer } from "./mcp";

describe("the server form", () => {
  it("keeps arguments as typed, one per line, and drops empty rows", () => {
    expect(
      toServer({
        ...emptyServer,
        name: " Files ",
        command: " npx ",
        args: "-y\n\n/home/u/My Folder\r\n",
        env: [
          { name: "TOKEN", value: " a b " },
          { name: "", value: "" },
        ],
      }),
    ).toEqual({
      server: { name: "Files", command: "npx", args: ["-y", "/home/u/My Folder"], cwd: null, env: { TOKEN: " a b " } },
    });
  });

  it("names what is missing", () => {
    const ok = { ...emptyServer, name: "a", command: "b" };
    expect(toServer({ ...ok, name: " " })).toEqual({ problem: "name" });
    expect(toServer({ ...ok, name: "x".repeat(41) })).toEqual({ problem: "name" });
    expect(toServer({ ...ok, command: "" })).toEqual({ problem: "command" });
    expect(toServer({ ...ok, env: [{ name: "A-B", value: "x" }] })).toEqual({ problem: "variable" });
    expect(toServer({ ...ok, env: [{ name: "A", value: "" }] })).toEqual({ problem: "variable" });
    const twice = { name: "A", value: "x" };
    expect(toServer({ ...ok, env: [twice, twice] })).toEqual({ problem: "duplicate" });
  });
});

describe("the usual configuration", () => {
  const files = { command: "npx", args: ["-y", "server"], env: { KEY: "v" } };
  const form = { name: "files", command: "npx", args: "-y\nserver", cwd: null, env: [{ name: "KEY", value: "v" }] };

  it("is read with and without the outer key", () => {
    expect(readConfig(JSON.stringify({ mcpServers: { files } }))).toEqual({ form });
    expect(readConfig(JSON.stringify({ files }))).toEqual({ form });
    expect(readConfig(JSON.stringify(files))).toEqual({ form: { ...form, name: "" } });
  });

  it.each([
    ["{", "json"],
    ["[]", "shape"],
    ['{"mcpServers": {}}', "none"],
    ['{"mcpServers": {"a": {"command": "x"}, "b": {"command": "y"}}}', "several"],
    ['{"mcpServers": {"a": {"url": "https://example.com"}}}', "remote"],
    ['{"a": {"command": 5}}', "shape"],
    ['{"a": {"command": "x", "args": [1]}}', "shape"],
    ['{"a": {"command": "x", "args": ["one\\ntwo"]}}', "shape"],
    ['{"a": {"command": "x", "env": {"N": 1}}}', "shape"],
  ])("%s is refused as %s", (text, problem) => {
    expect(readConfig(text)).toEqual({ problem });
  });
});
