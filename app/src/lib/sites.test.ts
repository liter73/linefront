import { expect, test } from "vitest";
import type { BaseMap, MapEvent, Site } from "./desk";
import { about, causes, change, heldBy, search } from "./sites";

const site = (name: string, people: number | null = null, more: Partial<Site> = {}): Site =>
  ({ name, kind: "Settlement", state: 0, x: 0, y: 0, people, powerMw: null, ...more });
const map = { sides: ["Запад", "Восток"], speeds: ["Наступление", "Отход"] } as unknown as BaseMap;
const event = (change: MapEvent["change"], ...found: number[]): MapEvent =>
  ({ date: 0, site: 0, change, causes: found });

test("поиск ищет по началу слов, крупные города раньше", () => {
  const sites = [site("Малый Орёл", 900), site("Орел", 500), site("Орёл", 300_000), site("Днепр")];
  expect(search(sites, "оре", 8)).toEqual([2, 1, 0]);
  expect(search(sites, " ОРЁ ", 2)).toEqual([2, 1]);
  expect(search(sites, "рёл", 8)).toEqual([]);
  expect(search(sites, "  ", 8)).toEqual([]);
});

test("поиск находит часть названия через дефис", () => {
  expect(search([site("Ивано-Франковск"), site("Ростов-на-Дону")], "фра", 8)).toEqual([0]);
});

test("объект описан словами", () => {
  const people = (count: number) => about(site("", count)).replaceAll("\u00a0", " ");
  expect(people(1)).toBe("Населённый пункт, 1 житель");
  expect(people(60_003)).toBe("Населённый пункт, 60 003 жителя");
  expect(about(site("", null, { kind: "PowerPlant", powerMw: 600 }))).toBe("Электростанция, 600 МВт");
  expect(about(site("", null, { kind: "Junction" }))).toBe("Узел дорог");
});

test("видно, кто держит объект и чем кончилось событие", () => {
  expect(heldBy(map, 2)).toBe("Держит: Запад");
  expect(heldBy(map, -2)).toBe("Держит: Восток");
  expect(heldBy(map, -1)).toBe("Спорный, последней держала сторона «Восток»");
  expect(heldBy(map, 0)).toBe("Линия фронта сюда не доходит");
  expect(change(map, event("Plus"))).toBe("Под контролем: Запад");
  expect(change(map, event("Minus"))).toBe("Под контролем: Восток");
  expect(change(map, event("Contested"))).toBe("Стал спорным");
  expect(causes(map, event("Plus", 0, 1))).toBe("Наступление, Отход");
});
