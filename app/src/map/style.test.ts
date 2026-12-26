import { expect, test } from "vitest";
import type { Site } from "../lib/desk";
import { metresPerPixel } from "../lib/plane";
import { firstZoom } from "./style";

const AREA = 1_792_000 * 1_536_000;

test("крупные города видны раньше мелких, а густота на экране не растёт", () => {
  const sites = Array.from({ length: 1000 }, (_, i) => ({ kind: "Settlement", people: 1000 + i }) as Site);
  const from = firstZoom(sites, AREA);
  expect(from[999]).toBeLessThan(from[0]!);
  for (const zoom of [5, 6, 7, 8]) {
    const shown = from.filter((first) => first <= zoom).length;
    const screens = AREA / (metresPerPixel(zoom) ** 2 * 1000 * 800);
    expect(shown / screens, `масштаб ${zoom}`).toBeLessThan(90);
  }
});
