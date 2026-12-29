import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { tsconfigPaths: true },
  // The address in `devUrl` of tauri.conf.json.
  server: { host: "127.0.0.1", port: 5173, strictPort: true },
  // Safari 17 is the oldest web engine: macOS 14.
  build: { target: "safari17", assetsInlineLimit: 0 },
  test: {
    environment: "jsdom",
    setupFiles: "./test/setup.ts",
    testTimeout: 30_000,
    // Slower ones are listed with their time.
    slowTestThreshold: 1_000,
    ...(process.env.GITHUB_ACTIONS && {
      reporters: ["default", "github-actions", ["junit", { outputFile: "test-results/junit.xml" }]],
    }),
  },
});
