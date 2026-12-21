import { describe, expect, it } from "vitest";
import { catalogs } from "../i18n/catalog";
import { formatCheckTime, launchNotice, progressText } from "./updates";

const en = catalogs.en.updates;
const de = catalogs.de.updates;

describe("launchNotice", () => {
  it("is silent for a normal start", () => {
    expect(launchNotice({ kind: "normal" }, en)).toBeNull();
  });
  it("explains each unusual start", () => {
    expect(launchNotice({ kind: "updatedFrom", from: "0.1.0" }, en)).toContain("0.1.0");
    expect(launchNotice({ kind: "updateNotApplied", target: "0.2.0" }, en)).toContain("did not install");
    expect(launchNotice({ kind: "downgraded", from: "0.3.0" }, en)).toContain("read-only");
    const loop = launchNotice({ kind: "crashLoop", from: "0.1.0", to: "0.2.0", launches: 4 }, en);
    expect(loop).toContain("4 times");
    expect(loop).toContain("0.1.0");
  });
});

describe("progressText", () => {
  it("is null while idle", () => {
    expect(progressText({ phase: "idle", downloaded: 0, total: null }, en)).toBeNull();
  });
  it("shows megabytes with and without a known total", () => {
    expect(progressText({ phase: "downloading", downloaded: 5_000_000, total: 20_000_000 }, en)).toBe(
      "Downloading 5.0 of 20.0 MB…",
    );
    expect(progressText({ phase: "downloading", downloaded: 1_500_000, total: null }, en)).toBe("Downloading 1.5 MB…");
  });
  it("names the other phases", () => {
    expect(progressText({ phase: "checking", downloaded: 0, total: null }, en)).toBe("Checking…");
    expect(progressText({ phase: "installing", downloaded: 0, total: null }, en)).toBe("Installing…");
    expect(progressText({ phase: "restarting", downloaded: 0, total: null }, en)).toBe("Restarting…");
  });
});

describe("formatCheckTime", () => {
  const now = 1_700_000_000_000;
  const s = now / 1000;
  it("handles never, minutes and hours", () => {
    expect(formatCheckTime(null, en, now)).toBe("never");
    expect(formatCheckTime(s - 10, en, now)).toBe("just now");
    expect(formatCheckTime(s - 5 * 60, en, now)).toBe("5 min ago");
    expect(formatCheckTime(s - 3 * 3600, en, now)).toBe("3 h ago");
  });
});

describe("German", () => {
  it("uses German words and decimal commas", () => {
    expect(progressText({ phase: "downloading", downloaded: 5_000_000, total: 20_000_000 }, de)).toBe(
      "5,0 von 20,0 MB werden heruntergeladen …",
    );
    expect(launchNotice({ kind: "crashLoop", from: "0.1.0", to: "0.2.0", launches: 4 }, de)).toContain("4-mal");
    expect(formatCheckTime(1_700_000_000 - 5 * 60, de, 1_700_000_000_000)).toBe("vor 5 Min.");
  });
  it("names known channels in German and shows unknown ones as they are", () => {
    expect(de.upToDate("stable")).toBe("Sky ist im Kanal „Stabil“ auf dem neuesten Stand.");
    expect(de.build("canary", "deb")).toContain("„canary“");
    expect(en.upToDate("stable")).toBe("Sky is up to date on the stable channel.");
  });
});
