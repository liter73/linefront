/**
 * Путь нового игрока в настоящем окне собранной программы Windows: создать мир, посчитать месяц,
 * закрыть программу и открыть мир снова. Отдельно от остальных проверок, потому что им хватает страниц.
 */
import { type ChildProcess, spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, expect, type Page, test } from "@playwright/test";

const PROGRAM =
  process.env.LINEFRONT_PROGRAM ??
  fileURLToPath(new URL("../../target/release/linefront-app.exe", import.meta.url));
const NAME = "Украина, 24 февраля 2022 года";
const WINDOW = "http://127.0.0.1:9333";

/** Запускает программу и подключается к её окну. От администратора порт включает политика, см. ci.yml. */
async function start(): Promise<{ program: ChildProcess; page: Page }> {
  const flag = { WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${new URL(WINDOW).port}` };
  const program = spawn(PROGRAM, { env: { ...process.env, ...flag }, stdio: "inherit" });
  let page: Page | undefined;
  await expect(async () => {
    expect(program.exitCode, "программа закрылась сама").toBeNull();
    const browser = await chromium.connectOverCDP(WINDOW);
    page = browser.contexts()[0]?.pages()[0];
    expect(page).toBeDefined();
  }).toPass({ timeout: 60_000 });
  return { program, page: page! };
}

async function close(program: ChildProcess) {
  program.kill();
  if (program.exitCode === null && program.signalCode === null) await once(program, "exit");
  // Браузер внутри окна закрывается чуть позже самой программы.
  await expect(async () => {
    expect(await fetch(WINDOW).catch(() => null)).toBeNull();
  }).toPass({ timeout: 30_000 });
}

test("собранная программа открывает настоящую карту, считает и помнит мир", async () => {
  const world = join(process.env.LOCALAPPDATA!, "io.github.liter73.linefront/worlds", `${NAME}.linefront`);
  expect(existsSync(world), "проверка начинается без сохранённых миров").toBe(false);
  // Библиотеки Visual C++ на чистой Windows нет, поэтому программа не должна её просить.
  expect(readFileSync(PROGRAM).includes("VCRUNTIME140")).toBe(false);

  const first = await start();
  await first.page.getByRole("button", { name: NAME }).click();
  const map = first.page.locator('[aria-busy="false"]');
  await expect(map).toBeVisible({ timeout: 60_000 });
  await expect(first.page.getByRole("alert"), "карта нарисована").toBeHidden();
  await expect(first.page.getByRole("heading", { level: 1 })).toHaveText("23 февраля 2022");
  await first.page.getByRole("button", { name: "30 дней", exact: true }).click();
  await expect(first.page.getByRole("heading", { level: 1 })).toHaveText("25 марта 2022", { timeout: 60_000 });
  await expect(map).toBeVisible();
  await first.page.screenshot({ path: "test-results/program.png" });
  await first.page.getByRole("button", { name: "Источники данных" }).click();
  await first.page.getByRole("button", { name: "Показать лицензии" }).click();
  await expect(first.page.getByRole("dialog")).toContainText("MapLibre contributors");
  await close(first.program);
  expect(existsSync(world)).toBe(true);

  const second = await start();
  await second.page.getByRole("button", { name: `${NAME} Посчитан до 25 марта 2022` }).click();
  await expect(second.page.getByRole("heading", { level: 1 })).toHaveText("25 марта 2022");
  await close(second.program);
});
