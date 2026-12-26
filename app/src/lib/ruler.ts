/** Масштабная линейка: круглая длина, которая помещается в отведённую ширину. */
import { metresPerPixel } from "./plane";

export interface Ruler {
  /** Длина одного отрезка. */
  km: number;
  segments: number;
  width: number;
}

export function rulerFor(zoom: number, room: number): Ruler {
  const metres = metresPerPixel(zoom);
  const fits = (km: number, segments: number) => (km * segments * 1000) / metres <= room;
  let best: Ruler = { km: 1, segments: 1, width: 1000 / metres };
  for (const power of [1, 10, 100, 1000]) {
    // Пять отрезков по 20 читаются хуже, чем четыре по 25, поэтому у каждого шага своё число.
    for (const [step, segments] of [[1, 4], [2, 5], [2.5, 4], [5, 4]] as const) {
      const km = step * power;
      if (Number.isInteger(km) && fits(km, segments)) {
        best = { km, segments, width: (km * segments * 1000) / metres };
      }
    }
  }
  return best;
}
