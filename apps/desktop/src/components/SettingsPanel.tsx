import { useEffect, useId, useRef, useState } from "react";
import type { usePull } from "../hooks/usePull";
import { useT } from "../i18n";
import { api, isTauri } from "../lib/api";
import { nextTabIndex } from "../lib/tabs";
import type { AppInfo, AppSettings, ProviderEntry, SettingsPatch } from "../lib/types";
import { GeneralSection } from "./GeneralSection";
import { MemorySection } from "./MemorySection";
import { ModelsSection } from "./ModelsSection";
import { PermissionsSection } from "./PermissionsSection";
import { ProvidersSection } from "./ProvidersSection";
import { ResourcesSection } from "./ResourcesSection";
import { ToolsSection } from "./ToolsSection";
import { UpdatesSection } from "./UpdatesSection";
import { UsageSection } from "./UsageSection";
import { VoiceSection } from "./VoiceSection";
import { Close } from "./icons";

export type SettingsSection = "general" | "providers" | "models" | "resources" | "usage" | "voice" | "memory" | "tools" | "permissions" | "updates";

/** Tab order; the labels come from `t.settings.sections`. */
const SECTIONS: readonly { id: SettingsSection }[] = [
  { id: "general" },
  { id: "providers" },
  { id: "models" },
  { id: "resources" },
  { id: "usage" },
  { id: "voice" },
  { id: "memory" },
  { id: "tools" },
  { id: "permissions" },
  { id: "updates" },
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
  const t = useT();
  const [section, setSection] = useState<SettingsSection>(initialSection);
  const [canRecognise, setCanRecognise] = useState(true);
  const heading = useRef<HTMLHeadingElement>(null);
  const tabs = useRef<(HTMLButtonElement | null)[]>([]);
  const idPrefix = useId();
  const tabId = (id: SettingsSection) => `${idPrefix}-tab-${id}`;
  const panelId = (id: SettingsSection) => `${idPrefix}-panel-${id}`;

  useEffect(() => {
    heading.current?.focus();
  }, []);

  useEffect(() => {
    if (!isTauri()) return;
    api
      .voiceStatus()
      .then((s) => setCanRecognise(s.available))
      .catch(() => undefined);
  }, []);
  // A build without the recognizer has nothing to set up; someone who had voice input on before
  // still finds the switch.
  const sections = SECTIONS.filter(
    (s) => s.id !== "voice" || canRecognise || section === "voice" || settings?.voice.enabled === true,
  );

  const onTabKeyDown = (e: React.KeyboardEvent, index: number) => {
    const next = nextTabIndex(e.key, index, sections.length);
    if (next === null) return;
    e.preventDefault();
    const target = sections[next];
    if (!target) return;
    setSection(target.id);
    tabs.current[next]?.focus();
  };

  return (
    <section aria-labelledby="settings-title" className="flex min-h-0 flex-1 flex-col">
      <div className="flex shrink-0 items-center gap-2 px-5 pt-4 pb-2">
        <h1
          id="settings-title"
          ref={heading}
          tabIndex={-1}
          className="flex-1 text-[19px] font-semibold tracking-[-0.03em] outline-none"
        >
          {t.settings.title}
        </h1>
        <button
          type="button"
          onClick={onClose}
          title={t.settings.backTitle}
          aria-label={t.settings.back}
          className="grid size-8 place-items-center rounded-full text-muted hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none"
        >
          <Close />
        </button>
      </div>
      {/* Tabs wrap to a second row in narrow windows: a hidden horizontal scroll left the last tabs
          out of reach for a mouse (seven tabs since V6-4 do not fit 420 px). */}
      <div
        role="tablist"
        aria-label={t.settings.sectionsLabel}
        className="flex shrink-0 flex-wrap gap-x-1 border-b border-line px-4"
      >
        {sections.map((s, index) => {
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
              className={`-mb-px shrink-0 border-b-2 px-2 py-2 text-[13px] whitespace-nowrap focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none ${
                selected
                  ? "border-accent font-semibold"
                  : "border-transparent text-muted hover:text-fg"
              }`}
            >
              {t.settings.sections[s.id]}
            </button>
          );
        })}
      </div>
      <div
        role="tabpanel"
        id={panelId(section)}
        aria-labelledby={tabId(section)}
        tabIndex={0}
        className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto px-5 py-4 focus-visible:ring-2 focus-visible:ring-accent/60 focus-visible:outline-none focus-visible:ring-inset"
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
        {section === "usage" && <UsageSection providers={providers} />}
        {section === "voice" && (
          <VoiceSection settings={settings} settingsError={settingsError} onSave={onSaveSettings} />
        )}
        {section === "memory" && <MemorySection />}
        {section === "tools" && (
          <ToolsSection settings={settings} settingsError={settingsError} onSave={onSaveSettings} />
        )}
        {section === "permissions" && <PermissionsSection />}
        {section === "updates" && <UpdatesSection />}
      </div>
    </section>
  );
}
