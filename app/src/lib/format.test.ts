import { expect, test } from "vitest";
import { dayOf, days, longDate, monthName, number, plural, sentence, weekday } from "./format";

const start = dayOf(2022, 1, 24);
/** Пробелы внутри числа неразрывные, а в тесте их удобнее видеть обычными. */
const spaced = (text: string) => text.replaceAll("\u00a0", " ");

test("дата пишется по-русски и без «г.»", () => {
  expect(longDate(start)).toBe("24 февраля 2022");
  expect(weekday(start)).toBe("четверг");
});

test("короткое название есть у каждого месяца", () => {
  const names = Array.from({ length: 12 }, (_, month) => monthName(dayOf(2022, month, 1)));
  expect(names).toEqual(
    ["янв", "февр", "март", "апр", "май", "июнь", "июль", "авг", "сент", "окт", "нояб", "дек"],
  );
});

test("в числах разделены тысячи, минус настоящий, минус нуля нет", () => {
  expect(spaced(number(1_038_302.4))).toBe("1 038 302");
  expect(number(1000)).not.toContain(" ");
  expect(spaced(number(-1545))).toBe("−1 545");
  expect(number(-0.2)).toBe("0");
});

test("слово согласовано с числом", () => {
  expect([1, 2, 5, 11, 12, 21, 22, 111, 1002].map(days).map(spaced)).toEqual(
    ["1 день", "2 дня", "5 дней", "11 дней", "12 дней", "21 день", "22 дня", "111 дней", "1 002 дня"],
  );
  expect(plural(0, "город", "города", "городов")).toBe("городов");
});

test("сообщение программы начинается с заглавной буквы", () => {
  expect(sentence("в этом мире нет карты")).toBe("В этом мире нет карты");
});
