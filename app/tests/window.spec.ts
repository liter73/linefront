import { test as base, expect, type Page } from "@playwright/test";
import { rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { tones } from "../src/map/tones.ts";
import { type Bridge, connect, startBridge } from "./bridge.ts";

const test = base.extend<{ bridge: Bridge }>({
  bridge: async ({ page }, use) => {
    const problems: string[] = [];
    page.on("pageerror", (error) => problems.push(error.message));
    page.on("console", (message) => {
      // Отказ программы посредник передаёт кодом 422, и браузер пишет об этом сам.
      if (message.type() !== "error" || message.text().includes("422")) return;
      problems.push(`${message.text()} ${message.location().url}`);
    });
    const bridge = await startBridge();
    await connect(page, bridge.url);
    await use(bridge);
    await bridge.stop();
    expect(problems, "ошибки страницы").toEqual([]);
  },
});

const map = (page: Page) => page.locator("[aria-busy]");
const ruler = (page: Page) => page.getByRole("slider", { name: "Показанный день" });
const button = (page: Page, name: string | RegExp) => page.getByRole("button", { name, exact: true });
const shown = (page: Page) => page.getByRole("heading", { level: 1 });

async function create(page: Page, name: RegExp) {
  await page.getByRole("button", { name }).click();
  await expect(map(page)).toHaveAttribute("aria-busy", "false");
}

async function count(page: Page, length: string) {
  await button(page, length).click();
  await expect(page.getByText("Посчитать дальше")).toBeHidden();
  await expect(page.getByText("Посчитать дальше")).toBeVisible({ timeout: 60_000 });
}

/** Карта без полос с кнопками сверху и снизу. `part` — доля ширины, считая слева. */
async function picture(page: Page, part = 1): Promise<Buffer> {
  await expect(map(page)).toHaveAttribute("aria-busy", "false");
  const box = (await map(page).boundingBox())!;
  return page.screenshot({
    clip: { x: box.x, y: box.y + 60, width: box.width * part, height: box.height - 110 },
  });
}

/** Сколько точек карты окрашено в этот цвет и где их середина. */
async function spot(page: Page, tone: string): Promise<{ count: number; x: number; y: number }> {
  const png = (await picture(page)).toString("base64");
  return page.evaluate(
    async ([png, tone]) => {
      const answer = await fetch(`data:image/png;base64,${png}`);
      const image = await createImageBitmap(await answer.blob());
      const canvas = new OffscreenCanvas(image.width, image.height).getContext("2d")!;
      canvas.drawImage(image, 0, 0);
      const { data } = canvas.getImageData(0, 0, image.width, image.height);
      const wanted = [1, 3, 5].map((at) => parseInt(tone!.slice(at, at + 2), 16));
      let [count, x, y] = [0, 0, 0];
      for (let i = 0; i < data.length; i += 4) {
        if (wanted.some((value, k) => Math.abs(data[i + k]! - value) > 3)) continue;
        count += 1;
        x += (i / 4) % image.width;
        y += Math.floor(i / 4 / image.width);
      }
      return { count, x: x / count, y: y / count };
    },
    [png, tone],
  );
}

test("линия фронта видна и движется вместе с датой", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await expect(shown(page)).toHaveText("1 января 2000");
  const before = { plus: await spot(page, tones.plus), minus: await spot(page, tones.minus) };
  expect(before.plus.count).toBeGreaterThan(300);
  expect(before.minus.count).toBeGreaterThan(300);
  expect((await spot(page, tones.plusWon)).count, "в первый день ничего не перешло").toBe(0);

  await count(page, "90 дней");
  await expect(shown(page)).toHaveText("31 марта 2000");
  expect((await spot(page, tones.plusWon)).count).toBeGreaterThan(10_000);
  const after = await spot(page, tones.plus);
  expect(after.x - before.plus.x, "линия ушла на восток").toBeGreaterThan(20);
  await expect(page.getByText("прибавила сторона «Западная республика»")).toBeVisible();

  // Прошлое не меняется: в первый день карта та же, что и была.
  await ruler(page).press("Home");
  await expect(shown(page)).toHaveText("1 января 2000");
  await expect.poll(() => spot(page, tones.plus)).toEqual(before.plus);
});

test("день сравнения меняет то, что считается переменами", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await count(page, "90 дней");
  const all = await spot(page, tones.plusWon);
  await ruler(page).press("PageDown");
  await expect(shown(page)).toHaveText("1 марта 2000");
  await button(page, "Сравнивать с этим днём").click();
  await expect(page.getByText("Перемены с 1 марта 2000")).toBeVisible();
  await expect(page.getByText("Это день сравнения.")).toBeVisible();
  await ruler(page).press("End");
  await expect(page.getByText("Перемены с 1 марта 2000")).toBeVisible();
  await expect(shown(page)).toHaveText("31 марта 2000");
  await expect.poll(async () => (await spot(page, tones.plusWon)).count).toBeLessThan(all.count * 0.9);
  await button(page, "С началом мира").click();
  await expect.poll(async () => (await spot(page, tones.plusWon)).count).toBe(all.count);
});

test("счёт можно остановить, а посчитанное остаётся в файле", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await button(page, "Год").click();
  await expect(ruler(page)).not.toHaveAttribute("aria-valuemax", "10957");
  await button(page, "Остановить счёт").click();
  await expect(page.getByText("Посчитать дальше")).toBeVisible();
  const last = Number(await ruler(page).getAttribute("aria-valuemax"));
  expect(last).toBeGreaterThan(10957);
  expect(last).toBeLessThan(10957 + 365);
  const date = (await shown(page).textContent())!;

  await button(page, "Все миры").click();
  await page.getByRole("button", { name: `Два берега Посчитан до ${date}` }).click();
  await expect(shown(page)).toHaveText(date);
  await expect(ruler(page)).toHaveAttribute("aria-valuemax", String(last));
  await count(page, "30 дней");
  await expect(ruler(page)).toHaveAttribute("aria-valuemax", String(last + 30));
});

test("удалённый в папке мир исчезает из списка", async ({ page, bridge }) => {
  await create(page, /Два берега/);
  await button(page, "Все миры").click();
  const saved = page.getByRole("button", { name: /Посчитан до/ });
  await expect(saved).toHaveCount(1);
  await expect(async () => rmSync(join(bridge.worlds, "Два берега.linefront"))).toPass();
  // Человек вернулся из проводника в окно программы.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect(saved).toHaveCount(0);
});

test("каждый слой выключается и возвращается", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await count(page, "90 дней");
  await button(page, "Слои").click();
  const names = await page.locator("fieldset label").allTextContents();
  expect(names).toEqual([
    "Города и объекты", "Дороги", "Железные дороги", "Границы областей", "Спорная зона", "Линия в день сравнения",
  ]);
  // Открытый список закрывает правую часть карты.
  const left = () => picture(page, 0.6);
  const whole = await left();
  for (const name of names) {
    const box = page.getByLabel(name, { exact: true });
    await box.uncheck();
    await expect.poll(async () => (await left()).equals(whole), name).toBe(false);
    await box.check();
    await expect.poll(async () => (await left()).equals(whole), name).toBe(true);
  }
});

test("карточка города открывается поиском и щелчком, история ведёт на нужный день", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await count(page, "90 дней");
  await page.keyboard.press("Control+f");
  await page.keyboard.type("зар");
  await expect(page.getByRole("listbox", { name: "Найдено" }).getByRole("option")).toHaveCount(1);
  await page.keyboard.press("Enter");
  await expect(shown(page)).toHaveText("Заречный");
  await expect(page.getByText("Держит: Западная республика", { exact: true })).toBeVisible();

  // Город теперь посередине карты. Щелчок мимо закрывает карточку, щелчок по городу открывает.
  await expect(map(page)).toHaveAttribute("aria-busy", "false");
  const box = (await map(page).boundingBox())!;
  const [x, y] = [box.x + box.width / 2, box.y + box.height / 2];
  await expect(async () => {
    await page.mouse.click(x + 60, y + 60);
    await expect(shown(page)).toHaveText("31 марта 2000", { timeout: 1000 });
  }).toPass();
  await page.mouse.click(x, y);
  await expect(shown(page)).toHaveText("Заречный");

  await page.getByRole("button", { name: /24 марта 2000/ }).click();
  await expect(ruler(page)).toHaveAttribute("aria-valuetext", "24 марта 2000");
  await expect(page.getByText("Спорный, последней держала сторона «Восточный союз»")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(shown(page)).toHaveText("24 марта 2000");
});

test("карта занята с того мига, как ей показали новое", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  // Первый кадр на медленном компьютере запаздывает, и до него карта выглядела бы готовой.
  const busy = async (key: string) => {
    await expect(map(page)).toHaveAttribute("aria-busy", "false");
    const atChange = await page.evaluateHandle(() => {
      const title = () => [...document.querySelectorAll("h1")].map((h1) => h1.textContent).join();
      const before = title();
      const answer = new Promise<string | null>((done) => {
        new MutationObserver((_, watcher) => {
          if (title() === before) return;
          watcher.disconnect();
          done(document.querySelector("[aria-busy]")!.getAttribute("aria-busy"));
        }).observe(document.body, { childList: true, characterData: true, subtree: true });
      });
      return { answer };
    });
    await page.keyboard.press(key);
    return atChange.evaluate(({ answer }) => answer);
  };
  await page.keyboard.press("Control+f");
  await page.keyboard.type("зар");
  await expect(page.getByRole("listbox", { name: "Найдено" }).getByRole("option")).toHaveCount(1);
  expect(await busy("Enter"), "перелёт к городу").toBe("true");
  expect(await busy("Escape"), "город больше не отмечен").toBe("true");

  await count(page, "30 дней");
  await ruler(page).focus();
  expect(await busy("Home"), "другой день").toBe("true");
});

test("лентой управляют мышь и клавиатура", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await count(page, "90 дней");
  const steps = [
    ["Home", "1 января 2000"], ["ArrowLeft", "1 января 2000"], ["ArrowRight", "2 января 2000"],
    ["PageUp", "1 февраля 2000"], ["ArrowLeft", "31 января 2000"], ["End", "31 марта 2000"],
    ["ArrowRight", "31 марта 2000"], ["PageDown", "1 марта 2000"],
  ] as const;
  for (const [key, date] of steps) {
    await ruler(page).press(key);
    await expect(shown(page), key).toHaveText(date);
  }
  const box = (await ruler(page).boundingBox())!;
  await page.mouse.move(box.x + box.width * 0.6, box.y + 40);
  await page.mouse.down();
  await page.mouse.move(box.x + 1, box.y + 40, { steps: 5 });
  await page.mouse.up();
  await expect(shown(page)).toHaveText("1 января 2000");

  // Пробел запускает показ и останавливает его.
  await page.keyboard.press("Space");
  await expect(button(page, "Остановить показ")).toBeVisible();
  await expect(shown(page)).not.toHaveText("1 января 2000");
  await page.keyboard.press("Space");
  await expect(button(page, "Показать день за днём")).toBeVisible();
  // День, который уже читался, успевает появиться, но следующий не приходит.
  await page.waitForTimeout(300);
  const stopped = await shown(page).textContent();
  await page.waitForTimeout(400);
  await expect(shown(page)).toHaveText(stopped!);
});

test("показ доходит до последнего дня и останавливается сам", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await count(page, "30 дней");
  await page.getByLabel("Скорость показа").selectOption("30 дней в секунду");
  await button(page, "Показать день за днём").click();
  await expect(shown(page)).not.toHaveText("31 января 2000");
  await expect(button(page, "Показать день за днём")).toBeVisible();
  await expect(shown(page)).toHaveText("31 января 2000");
});

test("плохой файл назван словами, работать можно дальше", async ({ page, bridge }) => {
  writeFileSync(join(bridge.worlds, "Порча.linefront"), "это не мир");
  await page.reload();
  const broken = page.getByRole("button", { name: /Порча/ });
  await expect(broken).toBeDisabled();
  await expect(broken).toContainText("не является сохранением");

  // Мир первого этапа считается по дням, но карты в нём нет.
  const old = fileURLToPath(new URL("../../crates/lf-cli/tests/data/stage-1.linefront", import.meta.url));
  const cases = [
    [old, "нет карты"],
    [join(bridge.worlds, "Порча.linefront"), "не является сохранением"],
    [join(bridge.worlds, "Пропажа.linefront"), "не найден"],
  ] as const;
  for (const [path, text] of cases) {
    await page.evaluate((path) => Object.assign(window, { chosen: path }), path);
    await button(page, "Открыть файл").click();
    await expect(page.getByRole("alert")).toContainText(text);
  }
  await create(page, /Два берега/);
  await expect(shown(page)).toHaveText("1 января 2000");
});

test("без видеокарты окно объясняет, что случилось, и работает дальше", async ({ page, bridge: _ }) => {
  await page.addInitScript(() => {
    HTMLCanvasElement.prototype.getContext = () => null;
  });
  await page.reload();
  await create(page, /Два берега/);
  await expect(page.getByRole("alert")).toContainText("Карту нарисовать не удалось");
  await button(page, "Закрыть").click();
  await count(page, "30 дней");
  await ruler(page).press("Home");
  await expect(shown(page)).toHaveText("1 января 2000");
  await expect(page.getByRole("alert")).toBeHidden();
});

test("после сбоя видеокарты карта рисуется такой же", async ({ page, bridge: _ }) => {
  await create(page, /Два берега/);
  await count(page, "30 дней");
  await button(page, "Слои").click();
  await page.getByLabel("Дороги", { exact: true }).uncheck();
  await button(page, "Слои").click();
  const before = await picture(page);
  // То же браузер сообщает, когда перезапустился драйвер или компьютер проснулся.
  await page.evaluate(async () => {
    const canvas = document.querySelector<HTMLCanvasElement>("canvas.maplibregl-canvas")!;
    const lose = canvas.getContext("webgl2")!.getExtension("WEBGL_lose_context")!;
    const heard = (name: string) =>
      new Promise((done) => canvas.addEventListener(name, done, { once: true }));
    const lost = heard("webglcontextlost");
    lose.loseContext();
    await lost;
    // Вернуть рисование можно, только когда о потере узнали все.
    await new Promise((done) => setTimeout(done, 200));
    const restored = heard("webglcontextrestored");
    lose.restoreContext();
    await restored;
  });
  await expect(async () => {
    expect((await picture(page)).equals(before)).toBe(true);
  }).toPass({ timeout: 10_000 });
});

for (const [width, height] of [[1280, 720], [1920, 1080]] as const) {
  test(`настоящая карта помещается в окно ${width}×${height}`, async ({ page, bridge: _ }) => {
    await page.setViewportSize({ width, height });
    const fits = async (what: string) => {
      const over = await page.evaluate(() => {
        const { scrollWidth, scrollHeight } = document.documentElement;
        return [scrollWidth - innerWidth, scrollHeight - innerHeight];
      });
      expect(over, what).toEqual([0, 0]);
    };
    await fits("начальный экран");
    await create(page, /Украина/);
    await fits("карта");
    for (const name of ["Слои", "Приблизить", "Источники данных", "Все миры", "30 дней", "90 дней", "Год"]) {
      await expect(button(page, name)).toBeInViewport({ ratio: 1 });
    }
    const box = (await map(page).boundingBox())!;
    expect((box.width * box.height) / (width * height), "карта занимает большую часть окна").toBeGreaterThan(0.6);

    await expect(shown(page)).toHaveText("23 февраля 2022");
    await expect(page.getByText("Линия стоит на месте, двигать её пока нечему")).toBeVisible();
    await expect(page.getByText("© OpenStreetMap contributors", { exact: true })).toBeVisible();
    expect((await spot(page, tones.plus)).count).toBeGreaterThan(500);
    await button(page, "Источники данных").click();
    await expect(page.getByRole("dialog")).toContainText("Copernicus");
    await button(page, "Показать лицензии").click();
    await expect(page.getByRole("dialog")).toContainText("MapLibre contributors");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("dialog")).toBeHidden();
    await page.getByRole("combobox", { name: "Найти город или объект" }).fill("Киев");
    await page.keyboard.press("Enter");
    await expect(shown(page)).toHaveText("Киев");
    await expect(page.getByText("Держит: Украина", { exact: true })).toBeVisible();
  });
}
