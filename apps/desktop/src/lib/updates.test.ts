import { describe, expect, it } from "vitest";
import { formatCheckTime, launchNotice, progressText } from "./updates";

describe("launchNotice", () => {
  it("is silent for a normal start", () => {
    expect(launchNotice({ kind: "normal" })).toBeNull();
  });
  it("explains each unusual start", () => {
    expect(launchNotice({ kind: "updatedFrom", from: "0.1.0" })).toContain("0.1.0");
    expect(launchNotice({ kind: "updateNotApplied", target: "0.2.0" })).toContain("did not install");
    expect(launchNotice({ kind: "downgraded", from: "0.3.0" })).toContain("read-only");
    const loop = launchNotice({ kind: "crashLoop", from: "0.1.0", to: "0.2.0", launches: 4 });
    expect(loop).toContain("4 times");
    expect(loop).toContain("0.1.0");
  });
});

describe("progressText", () => {
  it("is null while idle", () => {
    expect(progressText({ phase: "idle", downloaded: 0, total: null })).toBeNull();
  });
  it("shows megabytes with and without a known total", () => {
    expect(progressText({ phase: "downloading", downloaded: 5_000_000, total: 20_000_000 })).toBe(
      "Downloading 5.0 of 20.0 MB…",
    );
    expect(progressText({ phase: "downloading", downloaded: 1_500_000, total: null })).toBe("Downloading 1.5 MB…");
  });
  it("names the other phases", () => {
    expect(progressText({ phase: "checking", downloaded: 0, total: null })).toBe("Checking…");
    expect(progressText({ phase: "installing", downloaded: 0, total: null })).toBe("Installing…");
    expect(progressText({ phase: "restarting", downloaded: 0, total: null })).toBe("Restarting…");
  });
});

describe("formatCheckTime", () => {
  const now = 1_700_000_000_000;
  const s = now / 1000;
  it("handles never, minutes and hours", () => {
    expect(formatCheckTime(null, now)).toBe("never");
    expect(formatCheckTime(s - 10, now)).toBe("just now");
    expect(formatCheckTime(s - 5 * 60, now)).toBe("5 min ago");
    expect(formatCheckTime(s - 3 * 3600, now)).toBe("3 h ago");
  });
});
