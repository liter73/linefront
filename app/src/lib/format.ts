/** Числа и даты по-русски. */
import type { Day } from "./desk";

const DAY_MS = 86_400_000;
const at = (day: Day) => new Date(day * DAY_MS);
const written = (options: Intl.DateTimeFormatOptions) => {
  const format = new Intl.DateTimeFormat("ru-RU", { ...options, timeZone: "UTC" });
  return (day: Day) => format.format(at(day)).replace(/\sг\.$/, "");
};

/** «24 февраля 2022» */
export const longDate = written({ day: "numeric", month: "long", year: "numeric" });
export const weekday = written({ weekday: "long" });
/** «фев» */
export const monthName = (day: Day) => written({ month: "short" })(day).replace(".", "");

export const dateParts = (day: Day) => {
  const date = at(day);
  return { year: date.getUTCFullYear(), month: date.getUTCMonth(), day: date.getUTCDate() };
};
export const dayOf = (year: number, month: number, day: number): Day =>
  Math.round(Date.UTC(year, month, day) / DAY_MS);

const whole = new Intl.NumberFormat("ru-RU", { maximumFractionDigits: 0 });
/** Целое число. Тысячи разделены неразрывным пробелом, минус настоящий, а не дефис. */
export const number = (value: number) => whole.format(Math.round(value) || 0).replace("-", "−");

export function plural(count: number, one: string, few: string, many: string): string {
  const [last, tail] = [count % 10, count % 100];
  if (last === 1 && tail !== 11) return one;
  return last >= 2 && last <= 4 && (tail < 12 || tail > 14) ? few : many;
}

/** «30 дней», неразрывно */
export const days = (count: number) => `${number(count)}\u00a0${plural(count, "день", "дня", "дней")}`;

/** Первая буква заглавная: так начинается сообщение программы. */
export const sentence = (text: string) => text.charAt(0).toUpperCase() + text.slice(1);
