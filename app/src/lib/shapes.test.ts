import { expect, test } from "vitest";
import type { State } from "./desk";
import { landMesh, middle, outlines, polygons } from "./shapes";

/** Квадрат со стороной `size` с левым нижним углом в точке. */
const square = (x: number, y: number, size: number) =>
  [x, y, x + size, y, x + size, y + size, x, y + size, x, y];
const state = (side: State["side"], access: boolean, ...rings: number[][]): State =>
  ({ name: "", side, access, rings });

function area({ vertices, triangles }: ReturnType<typeof landMesh>): number {
  let sum = 0;
  for (let i = 0; i < triangles.length; i += 3) {
    const [a, b, c] = [0, 1, 2].map((k) => triangles[i + k]! * 4) as [number, number, number];
    const [ax, ay, bx, by] = [vertices[a]!, vertices[a + 1]!, vertices[b]!, vertices[b + 1]!];
    const [cx, cy] = [vertices[c]!, vertices[c + 1]!];
    sum += Math.abs((bx - ax) * (cy - ay) - (cx - ax) * (by - ay)) / 2;
  }
  return sum;
}

test("кольцо внутри кольца становится дырой, а остров в дыре снова сушей", () => {
  const [land, hole, island, far] = [square(0, 0, 100), square(20, 20, 60), square(40, 40, 10), square(200, 0, 10)];
  expect(polygons([island, hole, far, land])).toEqual([[island], [far], [land, hole]]);
});

test("треугольники покрывают ровно сушу и помнят сторону", () => {
  const mesh = landMesh([
    state(1, false, square(0, 0, 100), square(20, 20, 60)),
    state(-1, true, square(100, 0, 50)),
  ]);
  expect(area(mesh)).toBe(100 ** 2 - 60 ** 2 + 50 ** 2);
  expect([...mesh.vertices.slice(0, 4)]).toEqual([0, 0, 1, 0]);
  expect([...mesh.vertices.slice(-2)]).toEqual([-1, 1]);
});

test("общий край двух стран — граница и рисуется один раз, остальное — берег", () => {
  // Две страны рядом, общий край x = 100. Нижний край обеих лежит на краю листа.
  const { borders, coast } = outlines(
    [state(1, false, square(0, 0, 100)), state(-1, false, square(100, 0, 100))],
    (_, y) => y === 0,
  );
  expect(borders).toEqual([[100, 0, 100, 100]]);
  expect(coast).toEqual([[100, 100, 0, 100, 0, 0], [200, 0, 200, 100, 100, 100]]);
});

test("подпись встаёт в середину самой большой части страны", () => {
  expect(middle([square(500, 0, 10), square(0, 0, 100)])).toEqual({ at: [50, 50], area: 10_000 });
});
