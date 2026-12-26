import { expect, test } from "vitest";
import { boxOf, fromMap, metresPerPixel, toLine, toMap, WORLD_M } from "./plane";

/** Где точка окажется на экране: так MapLibre переводит градусы в точки. */
function pixel([lon, lat]: [number, number], zoom: number): [number, number] {
  const size = 512 * 2 ** zoom;
  const north = Math.asinh(Math.tan((lat * Math.PI) / 180)) / Math.PI;
  return [(lon / 360 + 0.5) * size, (0.5 - north / 2) * size];
}

test("карта не искажается: километр одинаков в центре и на краю листа", () => {
  const km = (x: number, y: number) => {
    const [ax, ay] = pixel(toMap(x, y), 9);
    const [bx, by] = pixel(toMap(x + 600, y + 800), 9);
    return Math.hypot(bx - ax, by - ay) * metresPerPixel(9);
  };
  for (const [x, y] of [[0, 0], [890_000, 760_000], [-890_000, -760_000]] as const) {
    expect(km(x, y)).toBeCloseTo(1000, 3);
  }
});

test("восток справа, север сверху", () => {
  const [[cx, cy], [ex], [, ny]] = [[0, 0], [1000, 0], [0, 1000]].map(([x, y]) =>
    pixel(toMap(x!, y!), 9),
  ) as [[number, number], [number, number], [number, number]];
  expect(ex).toBeGreaterThan(cx);
  expect(ny).toBeLessThan(cy);
});

test("метры возвращаются из градусов без потерь", () => {
  const [x, y] = fromMap(toMap(-123_456, 654_321));
  expect(x).toBeCloseTo(-123_456, 3);
  expect(y).toBeCloseTo(654_321, 3);
});

test("в точке экрана 2^(16 − масштаб) метров", () => {
  expect(metresPerPixel(16)).toBe(1);
  expect(metresPerPixel(6)).toBe(1024);
  expect(WORLD_M).toBe(33_554_432);
});

test("линия состоит из пар чисел, рамка охватывает все линии", () => {
  expect(toLine([0, 0, 1000, 0])).toEqual([toMap(0, 0), toMap(1000, 0)]);
  expect(boxOf([[0, 5, 10, -5], [-20, 1, 3, 2]])).toEqual([-20, -5, 10, 5]);
});
