import { useEffect, useId, useRef, useState } from "react";
import type { usePull } from "../hooks/usePull";
import { nextTabIndex } from "../lib/tabs";
import type { AppInfo, AppSettings, ProviderEntry, SettingsPatch } from "../lib/types";
import { GeneralSection } from "./GeneralSection";
import { ModelsSection } from "./ModelsSection";
import { PermissionsSection } from "./PermissionsSection";
import { ProvidersSection } from "./ProvidersSection";
import { ResourcesSection } from "./ResourcesSection";
import { UpdatesSection } from "./UpdatesSection";
import { ArrowLeft } from "./icons";

export type SettingsSection = "general" | "providers" | "models" | "resources" | "permissions" | "updates";

const SECTIONS: readonly { id: SettingsSection; label: string }[] = [
  { id: "general", label: "General" },
  { id: "providers", label: "Providers" },
  { id: "models", label: "Models" },
  { id: "resources", label: "Resources" },
  { id: "permissions", label: "Permissions" },
  { id: "updates", label: "Updates" },
];

interface Props {
  providers: ProviderEntry[];
  /** The provider selected in the model picker. */
  providerId: string;
  settings: AppSettings | null;
  /** Why the settings could not be loaded, if they could not. */
  settingsError: string | null;
  info: AppInfo | null;
  initialSection: SettingsSection;
  pull: ReturnType<typeof usePull>;
  /** Unsaved system prompt text kept from an earlier visit (invalid or rejected), or null. */
  systemPromptDraft: string | null;
  onSystemPromptDraft: (draft: string | null) => void;
  /** Saves a patch and resolves with the stored settings; rejects with the backend error. */
  onSaveSettings: (patch: SettingsPatch) => Promise<AppSettings>;
  onResetSettings: () => Promise<AppSettings>;
  /** Re-reads the provider list in the app after any change. */
  onChanged: () => Promise<void>;
  /** Called after a provider was removed, so the app can forget its remembered model. */
  onRemoved: (providerId: string) => void;
  onClose: () => void;
}

export function SettingsPanel({
  providers,
  providerId,
  settings,
  settingsError,
  info,
  initialSection,
  pull,
  systemPromptDraft,
  onSystemPromptDraft,
  onSaveSettings,
  onResetSettings,
  onChanged,
  onRemoved,
  onClose,
}: Props) {
  const [section, setSection] = useState<SettingsSection>(initialSection);
  const heading = useRef<HTMLHeadingElement>(null);
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  const idPrefix = useId();
  const tabId = (id: SettingsSection) => `${idPrefix}-tab-${id}`;
  const panelId = (id: SettingsSection) => `${idPrefix}-panel-${id}`;

  useEffect(() => {
    heading.current?.focus();
  }, []);

  const onTabKeyDown = (e: React.KeyboardEvent, index: number) => {
    const next = nextTabIndex(e.key, index, SECTIONS.length);
    if (next === null) return;
    e.preventDefault();
    const target = SECTIONS[next];
    if (!target) return;
    setSection(target.id);
    tabs.current[next]?.focus();
  };

  return (
    <section aria-labelledby="settings-title" className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-2 border-b border-black/5 px-3 py-2 dark:border-white/10">
        <button
          type="button"
          onClick={onClose}
          title="Back to chat (Esc)"
          aria-label="Back to chat"
          className="grid size-7 place-items-center rounded-md text-neutral-600 hover:bg-black/5 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none dark:text-neutral-400 dark:hover:bg-white/10"
        >
          <ArrowLeft />
        </button>
        <h1
          id="settings-title"
          ref={heading}
          tabIndex={-1}
          className="text-[13px] font-semibold tracking-tight outline-none"
        >
          Settings
        </h1>
      </div>
      <div
        role="tablist"
        aria-label="Settings sections"
        className="flex shrink-0 gap-0.5 overflow-x-auto border-b border-black/5 px-2 [scrollbar-width:none] dark:border-white/10"
      >
        {SECTIONS.map((s, index) => {
          const selected = s.id === section;
          return (
            <button
              key={s.id}
              ref={(el) => {
                tabs.current[index] = el;
              }}
              id={tabId(s.id)}
              type="button"
              role="tab"
              aria-selected={selected}
              aria-controls={panelId(s.id)}
              tabIndex={selected ? 0 : -1}
              onClick={() => setSection(s.id)}
              onKeyDown={(e) => onTabKeyDown(e, index)}
              className={`-mb-px shrink-0 border-b-2 px-1.5 py-1.5 text-[12px] whitespace-nowrap focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none ${
                selected
                  ? "border-accent font-semibold"
                  : "border-transparent text-neutral-600 hover:text-neutral-900 dark:text-neutral-400 dark:hover:text-white"
              }`}
            >
              {s.label}
            </button>
          );
        })}
      </div>
      <div
        role="tabpanel"
        id={panelId(section)}
        aria-labelledby={tabId(section)}
        tabIndex={0}
        className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none focus-visible:ring-inset"
      >
        {section === "general" && (
          <GeneralSection
            providers={providers}
            settings={settings}
            settingsError={settingsError}
            info={info}
            systemPromptDraft={systemPromptDraft}
            onSystemPromptDraft={onSystemPromptDraft}
            onSave={onSaveSettings}
            onReset={onResetSettings}
          />
        )}
        {section === "providers" && (
          <ProvidersSection providers={providers} onChanged={onChanged} onRemoved={onRemoved} />
        )}
        {section === "models" && (
          <ModelsSection providers={providers} currentProviderId={providerId} pull={pull} onChanged={onChanged} />
        )}
        {section === "resources" && (
          <ResourcesSection settings={settings} settingsError={settingsError} onSave={onSaveSettings} />
        )}
        {section === "permissions" && <PermissionsSection />}
        {section === "updates" && <UpdatesSection />}
      </div>
    </section>
  );
}
