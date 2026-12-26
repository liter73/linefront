import { expect, test } from "vitest";
import type { MapEvent } from "./desk";
import { dayOf } from "./format";
import { dayAt, marks, profile, scaleOf, steps, xOf } from "./timeline";

const first = dayOf(2022, 1, 23);

test("день и место на ленте переводятся друг в друга", () => {
  const scale = scaleOf(first, first + 700, null, 900);
  for (const day of [first, first + 1, first + 333, first + 700]) {
    expect(dayAt(scale, xOf(scale, day))).toBe(day);
  }
  expect(xOf(scale, first)).toBe(0);
  expect(xOf(scale, first + 700)).toBeLessThan(900);
});

test("лента нового мира не пустая, а пока идёт счёт, она вмещает цель", () => {
  expect(scaleOf(first, first, null, 900).end).toBeGreaterThan(first + 30);
  const counting = scaleOf(first, first + 10, first + 365, 900);
  expect(counting.end).toBeGreaterThan(first + 365);
});

test("отрезки идут подряд, чередуются и покрывают всю ленту", () => {
  for (const length of [1, 90, 365, 1500, 8000, 40_000]) {
    const scale = scaleOf(first, first + length, null, 900);
    const found = steps(scale);
    expect(found[0]!.from).toBe(first);
    expect(found.at(-1)!.to).toBe(scale.end);
    found.slice(1).forEach((step, i) => {
      expect(step.from).toBe(found[i]!.to);
      expect(step.dark).toBe(!found[i]!.dark);
    });
    // Отрезков не больше, чем глаз различает, и подписи не наезжают друг на друга.
    expect(found.length).toBeLessThan(40);
    const labels = found.filter((step) => step.label);
    expect(labels.length).toBeGreaterThan(0);
    labels.slice(1).forEach((step, i) => {
      const before = labels[i]!;
      const room = xOf(scale, step.from) - xOf(scale, before.from);
      expect(room, `${before.label} и ${step.label}`).toBeGreaterThan(before.label.length * 6);
    });
  }
});

test("первый отрезок называет месяц и год, январь — новый год", () => {
  const labels = steps(scaleOf(first, first + 365, null, 1200)).map((step) => step.label);
  expect(labels.slice(1, 4)).toEqual(["март", "апр", "май"]);
  expect(labels).toContain("2023");
});

test("профиль длинного мира прорежен, но последний день в нём есть", () => {
  const gained = Array.from({ length: 10_001 }, (_, i) => i);
  const scale = scaleOf(first, first + 10_000, null, 900);
  const points = profile(scale, gained);
  expect(points.length).toBeLessThan(1000);
  expect(points[0]).toEqual({ day: first, km2: 0 });
  expect(points.at(-1)).toEqual({ day: first + 10_000, km2: 10_000 });
});

test("на ленте отмечены только переходы из рук в руки, по отметке на день", () => {
  const event = (date: number, change: MapEvent["change"]) => ({ date, site: 0, change, causes: [] });
  const found = marks([
    event(3, "Contested"), event(5, "Plus"), event(5, "Plus"), event(5, "Minus"), event(9, "Edge"),
  ]);
  expect(found).toEqual([{ day: 5, side: "plus" }, { day: 5, side: "minus" }]);
});
