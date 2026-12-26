import { readdirSync, readFileSync } from "node:fs";
import { expect, test } from "vitest";
import type { SourceInfo } from "./desk";
import { credit, tableName, written } from "./tables";

const SCENARIOS = new URL("../../../data/scenarios/", import.meta.url);

test("авторы OpenStreetMap указаны на карте, если она из него взята", () => {
  const from = (source: string) => [{ source } as SourceInfo];
  expect(credit(from("Overture Maps; © OpenStreetMap contributors"))).toBe("© OpenStreetMap contributors");
  expect(credit(from("придумано"))).toBeNull();
});

test("дата данных пишется словами, а год остаётся годом", () => {
  expect(written("2026-12-16")).toBe("16 декабря 2026");
  expect(written("2021")).toBe("2021");
});

test("у каждой таблицы мира с картой есть русское название", () => {
  for (const key of ["ukraine-2022", "two-banks"]) {
    const text = readFileSync(new URL(`${key}/scenario.toml`, SCENARIOS), "utf8");
    const tables = [...text.matchAll(/^file = "(.+)"$/gm)].map(([, name]) => name!);
    expect(tables.length).toBeGreaterThan(3);
    for (const table of tables) expect(tableName(table), table).not.toBe(table);
  }
  expect(readdirSync(SCENARIOS)).toContain("ukraine-2022");
});
