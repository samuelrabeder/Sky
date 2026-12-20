import { describe, expect, it } from "vitest";
import { createSelectionStore, modelKey, PROVIDER_KEY, type KeyValueStorage } from "./selection";

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  const storage: KeyValueStorage = {
    getItem: (k) => data.get(k) ?? null,
    setItem: (k, v) => void data.set(k, v),
    removeItem: (k) => void data.delete(k),
  };
  return { storage, data };
}

describe("createSelectionStore", () => {
  it("remembers the provider and one model per provider", () => {
    const { storage } = memoryStorage();
    const store = createSelectionStore(storage);
    store.setProvider("openai");
    store.setModel("openai", "gpt-x");
    store.setModel("ollama", "llama3");
    expect(store.provider()).toBe("openai");
    expect(store.model("openai")).toBe("gpt-x");
    expect(store.model("ollama")).toBe("llama3");
    expect(store.model("other")).toBeNull();
  });

  it("is shared across store instances on the same storage", () => {
    const { storage } = memoryStorage();
    createSelectionStore(storage).setModel("ollama", "m");
    expect(createSelectionStore(storage).model("ollama")).toBe("m");
  });

  it("reads the pre-chapter-05 Ollama key", () => {
    const { storage } = memoryStorage({ "sky.model.ollama": "llama3.2" });
    expect(createSelectionStore(storage).model("ollama")).toBe("llama3.2");
    expect(modelKey("ollama")).toBe("sky.model.ollama");
  });

  it("does not store an empty model and forgets a removed provider", () => {
    const { storage, data } = memoryStorage();
    const store = createSelectionStore(storage);
    store.setModel("ollama", "");
    expect(data.has(modelKey("ollama"))).toBe(false);
    store.setModel("ollama", "m");
    store.forget("ollama");
    expect(store.model("ollama")).toBeNull();
  });

  it("never stores anything but ids and model names", () => {
    const { storage, data } = memoryStorage();
    const store = createSelectionStore(storage);
    store.setProvider("openai");
    store.setModel("openai", "gpt-x");
    expect([...data.keys()].sort()).toEqual([PROVIDER_KEY, modelKey("openai")].sort());
  });

  it("survives missing or failing storage", () => {
    const broken: KeyValueStorage = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("quota");
      },
      removeItem: () => {
        throw new Error("denied");
      },
    };
    for (const store of [createSelectionStore(null), createSelectionStore(broken)]) {
      store.setProvider("x");
      store.setModel("x", "m");
      store.forget("x");
      expect(store.provider()).toBeNull();
      expect(store.model("x")).toBeNull();
    }
  });
});
