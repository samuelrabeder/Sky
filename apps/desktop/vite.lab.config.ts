import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// The UI lab is a development and test tool. It is built from lab.html, which the production
// build (vite.config.ts, input index.html) never includes.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: { port: 1430, strictPort: true, host: "127.0.0.1" },
  preview: { port: 1430, strictPort: true, host: "127.0.0.1" },
  build: {
    target: "es2022",
    outDir: "dist-lab",
    rolldownOptions: { input: "lab.html" },
  },
});
