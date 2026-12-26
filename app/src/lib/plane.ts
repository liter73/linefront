/**
 * Плоскость театра внутри карты MapLibre.
 *
 * MapLibre рисует мир в проекции Меркатора, а карта театра уже плоская и равновеликая. Поэтому
 * метры театра подставляются вместо координат Меркатора, и карта выводится без искажений. Градусы,
 * которые при этом получает MapLibre, условные: настоящих широт и долгот в окне нет.
 */
import type { Path } from "./desk";

/** Сторона условного мира в метрах. На масштабе z в точке экрана 2^(16 − z) метров. */
export const WORLD_M = 512 * 2 ** 16;

export type Position = [number, number];

export function toMap(x: number, y: number): Position {
  const north = Math.atan(Math.sinh((2 * Math.PI * y) / WORLD_M));
  return [(x / WORLD_M) * 360, (north * 180) / Math.PI];
}

export function fromMap([lon, lat]: Position): Position {
  const north = Math.asinh(Math.tan((lat * Math.PI) / 180));
  return [(lon / 360) * WORLD_M, (north / (2 * Math.PI)) * WORLD_M];
}

export const metresPerPixel = (zoom: number) => WORLD_M / (512 * 2 ** zoom);

export function toLine(path: Path): Position[] {
  const line: Position[] = [];
  for (let i = 0; i + 1 < path.length; i += 2) line.push(toMap(path[i]!, path[i + 1]!));
  return line;
}

/** Прямоугольник [запад, юг, восток, север] в метрах. */
export type Box = [number, number, number, number];

export function boxOf(paths: Path[]): Box {
  const box: Box = [Infinity, Infinity, -Infinity, -Infinity];
  for (const path of paths) {
    for (let i = 0; i + 1 < path.length; i += 2) {
      box[0] = Math.min(box[0], path[i]!);
      box[1] = Math.min(box[1], path[i + 1]!);
      box[2] = Math.max(box[2], path[i]!);
      box[3] = Math.max(box[3], path[i + 1]!);
    }
  }
  return box;
}
