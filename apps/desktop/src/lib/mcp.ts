import type { NewMcpServer } from "./types";

// The form for a tool server, and reading the JSON that server projects print in their instructions.

/** Limits of the backend (`src-tauri/src/mcp.rs`). */
export const MAX_NAME = 40;
export const MAX_VARIABLES = 8;

export interface ServerForm {
  name: string;
  command: string;
  /** One argument per line; spaces inside a line belong to the argument. */
  args: string;
  cwd: string | null;
  env: { name: string; value: string }[];
}

export const emptyServer: ServerForm = { name: "", command: "", args: "", cwd: null, env: [] };

export type FormProblem = "name" | "command" | "variable" | "duplicate";

/** What is sent to the backend, or what is missing. Empty variable rows are ignored. */
export function toServer(form: ServerForm): { server: NewMcpServer } | { problem: FormProblem } {
  const name = form.name.trim();
  if (name === "" || Array.from(name).length > MAX_NAME) return { problem: "name" };
  const command = form.command.trim();
  if (command === "") return { problem: "command" };
  const env: Record<string, string> = {};
  for (const row of form.env) {
    const variable = row.name.trim();
    if (variable === "" && row.value === "") continue;
    if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(variable) || row.value === "") return { problem: "variable" };
    if (Object.hasOwn(env, variable)) return { problem: "duplicate" };
    env[variable] = row.value;
  }
  const args = form.args.split("\n").map((a) => a.replace(/\r$/, "")).filter((a) => a.trim() !== "");
  return { server: { name, command, args, cwd: form.cwd, env } };
}

export type ConfigProblem = "json" | "none" | "several" | "remote" | "shape";

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/**
 * Reads the usual configuration (`{"mcpServers": {"name": {"command", "args", "env"}}}`, with or
 * without the outer key) into the form. It only fills the form: nothing is saved or started.
 */
export function readConfig(text: string): { form: ServerForm } | { problem: ConfigProblem } {
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch {
    return { problem: "json" };
  }
  if (!isObject(data)) return { problem: "shape" };
  const inner = data.mcpServers ?? data.servers ?? data;
  if (!isObject(inner)) return { problem: "shape" };
  // One server without a name around it.
  const entries = "command" in inner || "url" in inner ? [["", inner] as const] : Object.entries(inner);
  const first = entries[0];
  if (!first) return { problem: "none" };
  if (entries.length > 1) return { problem: "several" };
  const [name, server] = first;
  if (!isObject(server)) return { problem: "shape" };
  if (!("command" in server) && "url" in server) return { problem: "remote" };
  const { command, args = [], env = {}, cwd = null } = server;
  if (
    typeof command !== "string" ||
    !Array.isArray(args) ||
    // A line break would split the argument in the form.
    !args.every((a): a is string => typeof a === "string" && !a.includes("\n")) ||
    !isObject(env) ||
    !Object.values(env).every((v) => typeof v === "string") ||
    Object.keys(env).length > MAX_VARIABLES ||
    (cwd !== null && typeof cwd !== "string")
  ) {
    return { problem: "shape" };
  }
  return {
    form: {
      name: Array.from(name).slice(0, MAX_NAME).join(""),
      command,
      args: args.join("\n"),
      cwd,
      env: Object.entries(env).map(([n, value]) => ({ name: n, value: value as string })),
    },
  };
}
