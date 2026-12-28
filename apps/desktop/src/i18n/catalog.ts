import * as chat from "./messages/chat";
import * as diff from "./messages/diff";
import * as dot from "./messages/dot";
import * as folders from "./messages/folders";
import * as history from "./messages/history";
import * as mcp from "./messages/mcp";
import * as memory from "./messages/memory";
import * as models from "./messages/models";
import * as permissionPrompt from "./messages/permissionPrompt";
import * as permissions from "./messages/permissions";
import * as projects from "./messages/projects";
import * as providers from "./messages/providers";
import * as queue from "./messages/queue";
import * as resources from "./messages/resources";
import * as settings from "./messages/settings";
import * as titleBar from "./messages/titleBar";
import * as tools from "./messages/tools";
import * as updates from "./messages/updates";
import * as usage from "./messages/usage";
import * as voice from "./messages/voice";

export type Lang = "en" | "de";

const en = {
  chat: chat.en,
  diff: diff.en,
  dot: dot.en,
  folders: folders.en,
  history: history.en,
  mcp: mcp.en,
  memory: memory.en,
  models: models.en,
  permissionPrompt: permissionPrompt.en,
  permissions: permissions.en,
  projects: projects.en,
  providers: providers.en,
  queue: queue.en,
  resources: resources.en,
  settings: settings.en,
  titleBar: titleBar.en,
  tools: tools.en,
  updates: updates.en,
  usage: usage.en,
  voice: voice.en,
};

/** Every UI string, by area. German must have exactly the same shape (checked by the compiler). */
export type Catalog = typeof en;

const de: Catalog = {
  chat: chat.de,
  diff: diff.de,
  dot: dot.de,
  folders: folders.de,
  history: history.de,
  mcp: mcp.de,
  memory: memory.de,
  models: models.de,
  permissionPrompt: permissionPrompt.de,
  permissions: permissions.de,
  projects: projects.de,
  providers: providers.de,
  queue: queue.de,
  resources: resources.de,
  settings: settings.de,
  titleBar: titleBar.de,
  tools: tools.de,
  updates: updates.de,
  usage: usage.de,
  voice: voice.de,
};

export const catalogs: Record<Lang, Catalog> = { en, de };
