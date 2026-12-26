/**
 * Рисует картинки, которые выглядят как сама программа: начальный экран, README и значок.
 *
 *     cargo build --release -p linefront-app --example bridge
 *     npm run build && npm run pictures && npm run build
 */
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { chromium, type Page } from "@playwright/test";
import { connect, startBridge } from "../tests/bridge.ts";

const file = (path: string) => fileURLToPath(new URL(`../${path}`, import.meta.url));
const PANEL = 348;

/** Снимок окна или его части в формате WebP. */
async function save(page: Page, path: string, clip?: { width: number; height: number }) {
  await page.waitForTimeout(500);
  await page.locator('[aria-busy="false"]').waitFor();
  const png = (await page.screenshot(clip && { clip: { x: 0, y: 0, ...clip } })).toString("base64");
  const webp = await page.evaluate(async (png) => {
    const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
    const canvas = new OffscreenCanvas(image.width, image.height);
    canvas.getContext("2d")!.drawImage(image, 0, 0);
    const blob = await canvas.convertToBlob({ type: "image/webp", quality: 0.9 });
    return [...new Uint8Array(await blob.arrayBuffer())];
  }, png);
  writeFileSync(file(path), Buffer.from(webp));
  console.log(path, Math.round(webp.length / 1024), "КБ");
}

/** Значок Windows: несколько картинок PNG под общим оглавлением. */
function ico(images: { size: number; png: Buffer }[]): Buffer {
  const head = Buffer.alloc(6 + 16 * images.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(images.length, 4);
  let at = head.length;
  images.forEach(({ size, png }, i) => {
    const entry = 6 + 16 * i;
    // Сторона 256 записывается нулём.
    head.writeUInt8(size % 256, entry);
    head.writeUInt8(size % 256, entry + 1);
    head.writeUInt16LE(1, entry + 4);
    head.writeUInt16LE(32, entry + 6);
    head.writeUInt32LE(png.length, entry + 8);
    head.writeUInt32LE(at, entry + 12);
    at += png.length;
  });
  return Buffer.concat([head, ...images.map(({ png }) => png)]);
}

const browser = await chromium.launch({
  args: ["--use-angle=swiftshader", "--enable-unsafe-swiftshader", "--ignore-gpu-blocklist"],
});
const bridge = await startBridge();
try {
  const page = await browser.newPage();
  const world = async (name: RegExp, days: string[]) => {
    await page.goto(bridge.url);
    await page.getByRole("button", { name }).first().click();
    for (const count of days) {
      await page.getByRole("button", { name: count, exact: true }).click();
      await page.getByText("Посчитать дальше").waitFor({ state: "hidden" });
      await page.getByText("Посчитать дальше").waitFor();
    }
  };
  await connect(page, bridge.url);

  // Карта без кнопок, четыре к трём.
  const sheet = { width: 720, height: 540 };
  const strip = 105;
  await page.setViewportSize({ width: sheet.width + PANEL, height: sheet.height + strip });
  for (const [key, name, days] of [
    ["ukraine-2022", /Украина/, []],
    ["two-banks", /Два берега/, ["90 дней"]],
  ] as const) {
    await world(name, [...days]);
    await page.addStyleTag({ content: ".top, .bottom { visibility: hidden }" });
    await save(page, `src/pictures/${key}.webp`, sheet);
  }

  await page.setViewportSize({ width: 1360, height: 860 });
  await world(/Украина.*Посчитан/, []);
  await save(page, "../docs/pictures/map.webp");
  await world(/Два берега.*Посчитан/, ["30 дней"]);
  await save(page, "../docs/pictures/front.webp");

  const svg = readFileSync(file("src-tauri/icons/icon.svg"), "utf8");
  const icon = async (size: number) => {
    await page.setViewportSize({ width: size, height: size });
    await page.setContent(`<style>body{margin:0}svg{display:block}</style>${svg}`);
    return { size, png: await page.screenshot({ omitBackground: true }) };
  };
  writeFileSync(file("src-tauri/icons/icon.png"), (await icon(512)).png);
  const images = [];
  for (const size of [16, 24, 32, 48, 64, 256]) images.push(await icon(size));
  writeFileSync(file("src-tauri/icons/icon.ico"), ico(images));
} finally {
  await browser.close();
  await bridge.stop();
}
