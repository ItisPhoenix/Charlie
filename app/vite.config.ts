import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

const entry = (file: string) => fileURLToPath(new URL(`./${file}`, import.meta.url));

// Tauri serves the frontend from a bundled `dist`, so everything must be relative.
export default defineConfig({
  plugins: [react()],
  base: "./",
  clearScreen: false,
  server: { port: 5193, strictPort: true, host: "127.0.0.1", watch: { ignored: ["**/src-tauri/**"] } },
  build: {
    target: "chrome110",
    sourcemap: false,
    assetsInlineLimit: 0,
    rollupOptions: {
      input: {
        overlay: entry("index.html"),
        island: entry("island.html"),
        livepill: entry("livepill.html"),
        onboarding: entry("onboarding.html"),
      },
    },
  },
  test: { environment: "jsdom", include: ["tests/**/*.test.ts"] },
});
