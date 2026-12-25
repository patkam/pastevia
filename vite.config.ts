/// <reference types="vitest/config" />
import { readFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
import { configDefaults } from "vitest/config";
import {
  autoSendFor,
  desktopFor,
  updateNoticeFor,
  webPairingFor,
  windowsFor,
} from "./src-app/platform.ts";

const host = process.env.TAURI_DEV_HOST;
const tauriConf = JSON.parse(
  readFileSync(path.resolve(__dirname, "src-core/tauri.conf.json"), "utf8"),
);

export default defineConfig(() => ({
  plugins: [react(), tailwindcss()],
  define: {
    __APP_VERSION__: JSON.stringify(tauriConf.version),
    __DESKTOP__: JSON.stringify(desktopFor(process.env.TAURI_ENV_PLATFORM)),
    __WEB_PAIRING__: JSON.stringify(
      webPairingFor(process.env.TAURI_ENV_PLATFORM),
    ),
    __AUTO_SEND__: JSON.stringify(autoSendFor(process.env.TAURI_ENV_PLATFORM)),
    __UPDATE_NOTICE__: JSON.stringify(
      updateNoticeFor(process.env.TAURI_ENV_PLATFORM),
    ),
    __WINDOWS__: JSON.stringify(windowsFor(process.env.TAURI_ENV_PLATFORM)),
  },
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
    exclude: [...configDefaults.exclude, ".claude/**"],
    coverage: {
      provider: "v8",
      include: [
        "src-app/**/*.{ts,tsx}",
        "src-web-client/**/*.{ts,tsx}",
        "src-web/src/**/*.{ts,tsx}",
      ],
      exclude: [
        "src-app/main.tsx",
        "src-app/components/ui/**",
        "src-app/test/**",
        "src-app/**/*.test.{ts,tsx}",
        "src-app/vite-env.d.ts",
        "src-web-client/main.tsx",
        "src-web-client/wasm.ts",
        "src-web-client/pkg/**",
        "src-web-client/test/**",
        "src-web-client/**/*.test.{ts,tsx}",
        "src-web/src/client.ts",
        "src-web/**/*.test.{ts,tsx}",
      ],
      thresholds: { lines: 95, functions: 95, branches: 95, statements: 95 },
    },
  },
}));
