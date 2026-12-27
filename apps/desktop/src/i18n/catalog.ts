import * as chat from "./messages/chat";
import * as dot from "./messages/dot";
import * as history from "./messages/history";
import * as memory from "./messages/memory";
import * as models from "./messages/models";
import * as permissionPrompt from "./messages/permissionPrompt";
import * as permissions from "./messages/permissions";
import * as providers from "./messages/providers";
import * as resources from "./messages/resources";
import * as settings from "./messages/settings";
import * as titleBar from "./messages/titleBar";
import * as tools from "./messages/tools";
import * as updates from "./messages/updates";
import * as voice from "./messages/voice";

export type Lang = "en" | "de";

const en = {
  chat: chat.en,
  dot: dot.en,
  history: history.en,
  memory: memory.en,
  models: models.en,
  permissionPrompt: permissionPrompt.en,
  permissions: permissions.en,
  providers: providers.en,
  resources: resources.en,
  settings: settings.en,
  titleBar: titleBar.en,
  tools: tools.en,
  updates: updates.en,
  voice: voice.en,
};

/** Every UI string, by area. German must have exactly the same shape (checked by the compiler). */
export type Catalog = typeof en;

const de: Catalog = {
  chat: chat.de,
  dot: dot.de,
  history: history.de,
  memory: memory.de,
  models: models.de,
  permissionPrompt: permissionPrompt.de,
  permissions: permissions.de,
  providers: providers.de,
  resources: resources.de,
  settings: settings.de,
  titleBar: titleBar.de,
  tools: tools.de,
  updates: updates.de,
  voice: voice.de,
};

export const catalogs: Record<Lang, Catalog> = { en, de };
