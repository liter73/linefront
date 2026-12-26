import { expect, test } from "vitest";
import { metresPerPixel } from "./plane";
import { rulerFor } from "./ruler";

test("линейка на любом масштабе круглая, помещается и не слишком мала", () => {
  for (let zoom = 3; zoom <= 11.5; zoom += 0.25) {
    const { km, segments, width } = rulerFor(zoom, 210);
    expect(width).toBeLessThanOrEqual(210);
    expect(width, `масштаб ${zoom}`).toBeGreaterThan(84);
    expect(width * metresPerPixel(zoom)).toBeCloseTo(km * segments * 1000, 3);
    expect(String(km)).toMatch(/^(1|2|25|5)0*$/);
  }
});
