/** The subset of `Storage` used here; injectable so the logic is testable without a browser. */
export interface KeyValueStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
  removeItem(key: string): void;
}

export const PROVIDER_KEY = "sky.provider";
/** Kept identical to the pre-chapter-05 key so an existing Ollama choice survives the upgrade. */
export const modelKey = (providerId: string) => `sky.model.${providerId}`;

/**
 * Remembers the chosen provider and, per provider, the last chosen model. Storage failures
 * (disabled, quota) are ignored: the choice then simply is not remembered.
 */
export function createSelectionStore(storage: KeyValueStorage | null) {
  const read = (key: string) => {
    try {
      const value = storage?.getItem(key) ?? null;
      return value === "" ? null : value;
    } catch {
      return null;
    }
  };
  const write = (key: string, value: string) => {
    try {
      storage?.setItem(key, value);
    } catch {
      /* not remembered */
    }
  };
  return {
    provider: () => read(PROVIDER_KEY),
    setProvider: (providerId: string) => {
      write(PROVIDER_KEY, providerId);
    },
    model: (providerId: string) => read(modelKey(providerId)),
    setModel: (providerId: string, model: string) => {
      if (model) write(modelKey(providerId), model);
    },
    forget: (providerId: string) => {
      try {
        storage?.removeItem(modelKey(providerId));
      } catch {
        /* nothing to do */
      }
    },
  };
}

export type SelectionStore = ReturnType<typeof createSelectionStore>;
