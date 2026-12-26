/** Откуда взяты данные мира: названия таблиц, слова об уверенности, обязательное указание авторов. */
import type { SourceInfo } from "./desk";
import { dayOf, longDate } from "./format";

const TABLES: Record<string, string> = {
  "borders.geojson": "Границы и берега",
  "held.geojson": "Кто что держал в первый день",
  "water.geojson": "Реки и озёра",
  "sites.csv": "Города и объекты",
  "links.geojson": "Дороги",
  "relief.png": "Рельеф",
  "front_speed.csv": "Движение линии, заданное в сценарии",
  "scenario.toml": "Нормы и правила",
  "goods_accounts.csv": "Поставщики и склады",
  "goods_flows.csv": "Поставки",
  "people_accounts.csv": "Откуда приходят люди",
  "people_flows.csv": "Пополнение",
  "forces_establishments.csv": "Штаты подразделений",
  "forces_formations.csv": "Подразделения",
  "forces_links.csv": "Временное подчинение и снабжение",
  "forces_reserves.csv": "Резервы штабов",
  "forces_use.csv": "Нормы расхода",
  "forces_activity.csv": "Участие в боях, заданное в сценарии",
};

export const tableName = (table: string) => TABLES[table] ?? table;

/** Дата данных словами. У некоторых источников известен только год. */
export function written(asOf: string): string {
  const [year, month, day] = asOf.split("-").map(Number);
  return month && day ? longDate(dayOf(year!, month - 1, day)) : asOf;
}

export const CONFIDENCE: Record<SourceInfo["confidence"], string> = {
  confirmed: "проверено по источнику",
  estimated: "оценка",
  assumption: "предположение",
};

/** Короткая строка на самой карте: лицензия OpenStreetMap требует, чтобы её было видно всегда. */
export const credit = (sources: SourceInfo[]) =>
  sources.some(({ source }) => source.includes("OpenStreetMap")) ? "© OpenStreetMap contributors" : null;
