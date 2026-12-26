import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  // Окно работает во встроенном браузере Windows и Linux не старше 2023 года.
  build: { target: ["chrome111", "safari16.4"], chunkSizeWarningLimit: 1600 },
  // Проверки из папки tests открывают окно целиком, их запускает Playwright.
  test: { include: ["src/**/*.test.ts"] },
});
