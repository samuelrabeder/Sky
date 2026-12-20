import { defineConfig } from "@playwright/test";

// End-to-end tests run in Chromium against the UI lab (`npm run lab`) and the app harness. The
// Tauri WebViews (WebView2, WKWebView, WebKitGTK) are not covered; see docs/qa/TEST_MATRIX.md.
// SKY_CHROMIUM points at a Chromium binary when Playwright's own download is not available.
const executablePath = process.env.SKY_CHROMIUM;

export default defineConfig({
  testDir: "e2e",
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [["list"], ["html", { open: "never" }]] : "list",
  timeout: 20_000,
  expect: { timeout: 5_000 },
  use: {
    baseURL: "http://127.0.0.1:1430",
    trace: "off",
    launchOptions: executablePath ? { executablePath, args: ["--no-sandbox"] } : { args: ["--no-sandbox"] },
  },
  projects: [{ name: "chromium", use: { browserName: "chromium", viewport: { width: 1280, height: 860 } } }],
  webServer: {
    command: "npx vite --config vite.lab.config.ts",
    url: "http://127.0.0.1:1430/lab.html",
    reuseExistingServer: true,
    timeout: 60_000,
  },
});
