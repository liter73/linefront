/** Подготовка фигур карты к рисованию. */
import earcut from "earcut";
import polylabel from "polylabel";
import type { Path, State } from "./desk";

/** Одна внешняя граница и дыры в ней. */
export type Polygon = [outer: Path, ...holes: Path[]];

/** Раскладывает кольца по многоугольникам: кольцо внутри нечётного числа других — дыра. */
export function polygons(rings: Path[]): Polygon[] {
  const inside = rings.map((ring, i) =>
    rings.filter((other, j) => i !== j && contains(other, ring[0]!, ring[1]!)),
  );
  const outer = rings.filter((_, i) => inside[i]!.length % 2 === 0);
  const found = new Map<Path, Polygon>(outer.map((ring) => [ring, [ring]]));
  rings.forEach((ring, i) => {
    const around = inside[i]!;
    if (around.length % 2 === 0) return;
    // Дыра принадлежит самому внутреннему из колец, которые её окружают.
    const depth = (other: Path) => inside[rings.indexOf(other)]!.length;
    const owner = around.reduce((a, b) => (depth(b) > depth(a) ? b : a));
    found.get(owner)?.push(ring);
  });
  return [...found.values()];
}

function contains(ring: Path, x: number, y: number): boolean {
  let within = false;
  for (let i = 0; i + 3 < ring.length; i += 2) {
    const [ax, ay, bx, by] = [ring[i]!, ring[i + 1]!, ring[i + 2]!, ring[i + 3]!];
    if (ay > y !== by > y && x < ((bx - ax) * (y - ay)) / (by - ay) + ax) within = !within;
  }
  return within;
}

export interface Mesh {
  /** По четыре числа на вершину: x, y, сторона, пустила ли страна войска. */
  vertices: Float32Array;
  triangles: Uint32Array;
}

/** Треугольники всей суши. */
export function landMesh(states: State[]): Mesh {
  const vertices: number[] = [];
  const triangles: number[] = [];
  for (const state of states) {
    for (const polygon of polygons(state.rings)) {
      const from = vertices.length / 4;
      const holes: number[] = [];
      let count = 0;
      for (const ring of polygon) {
        if (count > 0) holes.push(count);
        count += ring.length / 2;
        for (let i = 0; i + 1 < ring.length; i += 2) {
          vertices.push(ring[i]!, ring[i + 1]!, state.side, state.access ? 1 : 0);
        }
      }
      for (const i of earcut(polygon.flat(), holes)) triangles.push(from + i);
    }
  }
  return { vertices: new Float32Array(vertices), triangles: new Uint32Array(triangles) };
}

/** Сухопутные границы и берега. Граница проходит по двум странам сразу, берег только по одной. */
export function outlines(
  states: State[],
  onEdge: (x: number, y: number) => boolean,
): { borders: Path[]; coast: Path[] } {
  const key = (ax: number, ay: number, bx: number, by: number) =>
    ax < bx || (ax === bx && ay < by) ? `${ax},${ay},${bx},${by}` : `${bx},${by},${ax},${ay}`;
  const first = new Map<string, number>();
  const shared = new Set<string>();
  const each = (work: (state: number, ring: Path) => void) =>
    states.forEach((state, i) => state.rings.forEach((ring) => work(i, ring)));
  each((state, ring) => {
    for (let i = 0; i + 3 < ring.length; i += 2) {
      const edge = key(ring[i]!, ring[i + 1]!, ring[i + 2]!, ring[i + 3]!);
      if (first.has(edge)) shared.add(edge);
      else first.set(edge, state);
    }
  });
  const found = { borders: [] as Path[], coast: [] as Path[] };
  type Kind = keyof typeof found | null;
  each((state, ring) => {
    let path: Path = [];
    let kind: Kind = null;
    for (let i = 0; i + 3 < ring.length; i += 2) {
      const [ax, ay, bx, by] = [ring[i]!, ring[i + 1]!, ring[i + 2]!, ring[i + 3]!];
      const edge = key(ax, ay, bx, by);
      let next: Kind = null;
      if (shared.has(edge)) next = first.get(edge) === state ? "borders" : null;
      else if (!(onEdge(ax, ay) && onEdge(bx, by))) next = "coast";
      if (next !== kind) {
        if (kind) found[kind].push(path);
        path = [ax, ay];
        kind = next;
      }
      if (kind) path.push(bx, by);
    }
    if (kind) found[kind].push(path);
  });
  return found;
}

/** Место для подписи и площадь того, что она называет, м². */
export interface Spot {
  at: [number, number];
  area: number;
}

function centre(ring: Path): Spot {
  let [area, x, y] = [0, 0, 0];
  for (let i = 0; i + 3 < ring.length; i += 2) {
    const [ax, ay, bx, by] = [ring[i]!, ring[i + 1]!, ring[i + 2]!, ring[i + 3]!];
    const cross = ax * by - bx * ay;
    area += cross;
    x += (ax + bx) * cross;
    y += (ay + by) * cross;
  }
  return { at: [x / (3 * area), y / (3 * area)], area: Math.abs(area) / 2 };
}

const larger = (a: Spot, b: Spot) => (b.area > a.area ? b : a);

/** Центр тяжести самого большого кольца: так подписываются страны. */
export const middle = (rings: Path[]): Spot => rings.map(centre).reduce(larger);

/** Самое широкое место самой большой части: у изогнутого озера центр тяжести лежит на суше. */
export function widest(rings: Path[]): Spot {
  const [part, { area }] = polygons(rings)
    .map((polygon) => [polygon, centre(polygon[0])] as const)
    .reduce((a, b) => (b[1].area > a[1].area ? b : a));
  const points = part.map((ring) => {
    const pairs: number[][] = [];
    for (let i = 0; i + 1 < ring.length; i += 2) pairs.push([ring[i]!, ring[i + 1]!]);
    return pairs;
  });
  const [x, y] = polylabel(points, Math.sqrt(area) / 100);
  return { at: [x, y], area };
}

export function lengthOf(path: Path): number {
  let sum = 0;
  for (let i = 0; i + 3 < path.length; i += 2) {
    sum += Math.hypot(path[i + 2]! - path[i]!, path[i + 3]! - path[i + 1]!);
  }
  return sum;
}
