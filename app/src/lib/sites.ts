/** Слова об объектах карты и их судьбе. */
import type { BaseMap, Control, MapEvent, Site, SiteKind } from "./desk";
import { number, plural } from "./format";

export const KINDS: Record<SiteKind, string> = {
  Settlement: "Населённый пункт",
  Junction: "Узел дорог",
  Port: "Порт",
  PowerPlant: "Электростанция",
  Industry: "Предприятие",
};

/** «Город, 60 000 жителей» и подобное. */
export function about(site: Site): string {
  const parts: string[] = [KINDS[site.kind]];
  if (site.people !== null) {
    parts.push(`${number(site.people)} ${plural(site.people, "житель", "жителя", "жителей")}`);
  }
  if (site.powerMw !== null) parts.push(`${number(site.powerMw)} МВт`);
  return parts.join(", ");
}

/** Номер стороны в списке названий: 0 у «плюса», 1 у «минуса». */
export const sideOf = (sign: number) => (sign > 0 ? 0 : 1);

export function heldBy(map: BaseMap, control: Control): string {
  if (control === 0) return "Линия фронта сюда не доходит";
  const side = map.sides[sideOf(control)]!;
  return Math.abs(control) === 1 ? `Спорный, последней держала сторона «${side}»` : `Держит: ${side}`;
}

/** Что произошло с объектом, без его названия. */
export function change(map: BaseMap, event: MapEvent): string {
  switch (event.change) {
    case "Contested":
      return "Стал спорным";
    case "Plus":
      return `Под контролем: ${map.sides[0]}`;
    case "Minus":
      return `Под контролем: ${map.sides[1]}`;
    case "Edge":
      return "Линия дошла до края карты, дальше она не считается";
  }
}

export const causes = (map: BaseMap, event: MapEvent) =>
  event.causes.map((cause) => map.speeds[cause]!).join(", ");

const plain = (text: string) => text.toLocaleLowerCase("ru").replaceAll("ё", "е");

/** Объекты по началу названия, затем по началу любого слова в нём. Крупные раньше мелких. */
export function search(sites: Site[], text: string, limit: number): number[] {
  const wanted = plain(text.trim());
  if (!wanted) return [];
  const found: { id: number; rank: number; weight: number }[] = [];
  sites.forEach((site, id) => {
    const name = plain(site.name);
    const at = ` ${name.replaceAll("-", " ")}`.indexOf(` ${wanted.replaceAll("-", " ")}`);
    if (at < 0) return;
    found.push({ id, rank: Number(at > 0), weight: site.people ?? site.powerMw ?? 0 });
  });
  found.sort((a, b) => a.rank - b.rank || b.weight - a.weight);
  return found.slice(0, limit).map(({ id }) => id);
}
