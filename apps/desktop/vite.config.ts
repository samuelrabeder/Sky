import { defineConfig, type Plugin } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const host = process.env.TAURI_DEV_HOST;

/**
 * The KaTeX stylesheet lists each font as woff2, woff and ttf. The WebViews Sky runs in all read
 * woff2, so the other two sources are removed before Vite resolves them and they are not emitted.
 */
function katexWoff2Only(): Plugin {
  return {
    name: "sky-katex-woff2-only",
    enforce: "pre",
    transform(code, id) {
      if (!/[\\/]katex[\\/]dist[\\/]katex(\.min)?\.css$/.test(id.split("?")[0] ?? "")) return null;
      const out = code.replace(/,\s*url\([^)]*\.(woff|ttf)\)\s*format\("(woff|truetype)"\)/g, "");
      if (out.includes(".woff)") || out.includes(".ttf)")) this.error("KaTeX stylesheet: unexpected font list");
      return { code: out, map: null };
    },
  };
}

export default defineConfig({
  plugins: [katexWoff2Only(), react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    ws: host ? { protocol: "ws", host, port: 1421 } : undefined,
    watch: { ignored: ["**/src-tauri/**"] },
  },
  envPrefix: ["VITE_", "TAURI_ENV_"],
  build: {
    target: "es2022",
    // The Content-Security-Policy has no `data:` in font-src: small fonts (KaTeX) must stay files.
    assetsInlineLimit: 0,
    sourcemap: !!process.env.TAURI_ENV_DEBUG,
    // Two pages: the chat window and the Sky Dot window (V6-3), which loads only its own small bundle.
    rolldownOptions: { input: { main: "index.html", dot: "dot.html" } },
  },
  test: {
    environment: "node",
    include: ["src/**/*.test.ts"],
  },
});
