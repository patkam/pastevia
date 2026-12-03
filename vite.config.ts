/// <reference types="vitest/config" />
import path from "node:path";
import process from "node:process";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const host = process.env.TAURI_DEV_HOST;

export default defineConfig(() => ({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { "@": path.resolve(__dirname, "./src-app") },
  },

  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host
      ? {
          protocol: "ws",
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ["**/src-core/**"],
    },
  },

  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src-app/test/setup.ts"],
    coverage: {
      provider: "v8",
      include: ["src-app/**/*.{ts,tsx}"],
      exclude: [
        "src-app/main.tsx",
        "src-app/components/ui/**",
        "src-app/test/**",
        "src-app/**/*.test.{ts,tsx}",
        "src-app/vite-env.d.ts",
      ],
      thresholds: { lines: 95, functions: 95, branches: 95, statements: 95 },
    },
  },
}));
