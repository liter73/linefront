/** Разметка ленты дат: отрезки рамки, подписи, профиль перемен. */
import type { Day, MapEvent } from "./desk";
import { dateParts, dayOf, monthName } from "./format";

export interface Scale {
  first: Day;
  /** Правый край ленты: посчитанные дни и немного будущего. */
  end: Day;
  width: number;
}

export function scaleOf(first: Day, last: Day, goal: Day | null, width: number): Scale {
  const known = Math.max(last, goal ?? last);
  const ahead = Math.max(10, Math.round((known - first) * 0.06));
  return { first, end: Math.max(known + ahead, first + 60), width };
}

export const xOf = (scale: Scale, day: number) =>
  ((day - scale.first) / (scale.end - scale.first)) * scale.width;

export const dayAt = (scale: Scale, x: number): Day =>
  Math.round(scale.first + (x / scale.width) * (scale.end - scale.first));

export interface Step {
  from: Day;
  to: Day;
  dark: boolean;
  label: string;
  /** Начало года подписывается заметнее. */
  strong: boolean;
}

/** Делит ленту на месяцы, кварталы, годы или десятилетия — смотря сколько на них места. */
export function steps(scale: Scale): Step[] {
  const perDay = scale.width / (scale.end - scale.first);
  const months = [1, 3, 12, 60, 120].find((count) => count * 30.4 * perDay >= 26) ?? 600;
  const start = dateParts(scale.first);
  let index = Math.floor((start.year * 12 + start.month) / months);
  const found: Step[] = [];
  for (;;) {
    const at = (i: number) => dayOf(Math.floor((i * months) / 12), (i * months) % 12, 1);
    const [from, to] = [Math.max(at(index), scale.first), Math.min(at(index + 1), scale.end)];
    if (from >= scale.end) return found;
    const { year, month } = dateParts(from);
    const strong = months >= 12 || month === 0 || found.length === 0;
    // Первый отрезок называет и месяц, и год: иначе непонятно, откуда идёт счёт.
    let label = months >= 12 || month === 0 ? String(year) : monthName(from);
    if (found.length === 0 && months < 12) label = `${monthName(from)} ${year}`;
    const room = (to - from) * perDay;
    if (room < label.length * 6.4 + 4) label = "";
    found.push({ from, to, dark: index % 2 === 1, label, strong });
    index += 1;
  }
}

/** Точки профиля перемен. Дней больше, чем точек экрана, поэтому лишние пропускаются. */
export function profile(scale: Scale, gained: number[]): { day: Day; km2: number }[] {
  const step = Math.max(1, Math.floor((scale.end - scale.first) / scale.width));
  const points = [];
  for (let i = 0; i < gained.length; i += step) {
    points.push({ day: scale.first + i, km2: gained[i]! });
  }
  const last = gained.length - 1;
  if (last % step !== 0) points.push({ day: scale.first + last, km2: gained[last]! });
  return points;
}

/** Дни, когда объекты переходили из рук в руки: по дню на отметку. */
export function marks(events: MapEvent[]): { day: Day; side: "plus" | "minus" }[] {
  const found = new Map<string, { day: Day; side: "plus" | "minus" }>();
  for (const { date, change } of events) {
    if (change !== "Plus" && change !== "Minus") continue;
    const side = change === "Plus" ? "plus" : "minus";
    found.set(`${date} ${side}`, { day: date, side });
  }
  return [...found.values()];
}
