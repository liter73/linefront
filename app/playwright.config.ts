import { defineConfig } from "@playwright/test";

// Рисует видеокарта, а на сервере её нет, поэтому WebGL считает процессор.
const args = ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"];

export default defineConfig({
  testDir: "tests",
  timeout: 90_000,
  expect: { timeout: 20_000 },
  workers: 2,
  reporter: "list",
  projects: [
    {
      name: "window",
      testMatch: "window.spec.ts",
      use: {
        // На Windows окно программы рисует Edge, поэтому там проверяется он.
        channel: process.env.LINEFRONT_BROWSER,
        launchOptions: { args },
        viewport: { width: 1280, height: 720 },
        screenshot: "only-on-failure",
      },
    },
    // Собранная программа Windows. Браузер внутри неё свой, поэтому настройки ему не нужны.
    { name: "program", testMatch: "program.spec.ts" },
  ],
});
