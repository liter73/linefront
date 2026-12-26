/** Стиль карты: подготовка фигур сценария и слои, из которых она складывается. */
import type { FeatureCollection, Geometry } from "geojson";
import type { LayerSpecification, StyleSpecification } from "maplibre-gl";
import waterFont from "@fontsource/fira-sans-condensed/files/fira-sans-condensed-cyrillic-400-italic.woff2?url";
import waterLatin from "@fontsource/fira-sans-condensed/files/fira-sans-condensed-latin-400-italic.woff2?url";
import placeFont from "@fontsource/fira-sans-condensed/files/fira-sans-condensed-cyrillic-500-normal.woff2?url";
import placeLatin from "@fontsource/fira-sans-condensed/files/fira-sans-condensed-latin-500-normal.woff2?url";
import type { BaseMap, Path, Site, SiteKind } from "../lib/desk";
import { toLine, toMap, WORLD_M } from "../lib/plane";
import type { Spot } from "../lib/shapes";
import { lengthOf, middle, outlines, polygons, widest } from "../lib/shapes";
import { tones } from "./tones";

type Features = FeatureCollection<Geometry, Record<string, unknown>>;

const collection = (features: Features["features"]): Features => ({
  type: "FeatureCollection",
  features,
});

export const lines = (paths: Path[], properties: Record<string, unknown> = {}): Features =>
  collection([
    {
      type: "Feature",
      properties,
      geometry: { type: "MultiLineString", coordinates: paths.map(toLine) },
    },
  ]);

export const nothing = collection([]);

/** Линия фронта. У каждого куска своя длина: мелкие на мелком масштабе не рисуются. */
export const pieces = (paths: Path[]): Features =>
  collection(paths.flatMap((path) => lines([path], { km: lengthOf(path) / 1000 }).features));

const named = (shapes: { name: string; parts: Path[] }[]) =>
  collection(shapes.flatMap((shape) => lines(shape.parts, { name: shape.name }).features));

/** Отрезок рамки листа, метров. */
const FRAME_STEP = 100_000;

/** Рамка листа из светлых и тёмных отрезков по сто километров, как на бумажных картах. */
function frame(halfWidth: number, halfHeight: number): Features {
  const corners: [number, number][] = [
    [-halfWidth, -halfHeight],
    [halfWidth, -halfHeight],
    [halfWidth, halfHeight],
    [-halfWidth, halfHeight],
  ];
  const parts: Features["features"] = [];
  corners.forEach(([ax, ay], side) => {
    const [bx, by] = corners[(side + 1) % 4]!;
    const length = Math.hypot(bx - ax, by - ay);
    for (let from = 0, i = 0; from < length; from += FRAME_STEP, i++) {
      const at = (metres: number): [number, number] => {
        const share = Math.min(metres, length) / length;
        return [ax + (bx - ax) * share, ay + (by - ay) * share];
      };
      const path = [...at(from), ...at(from + FRAME_STEP)];
      parts.push(...lines([path], { dark: i % 2 }).features);
    }
  });
  return collection(parts);
}

/** Всё, что лежит вне листа. */
function outside(halfWidth: number, halfHeight: number): Features {
  const far = WORLD_M / 8;
  const box = (x: number, y: number) => toLine([-x, -y, x, -y, x, y, -x, y, -x, -y]);
  const coordinates = [box(far, far), box(halfWidth, halfHeight).reverse()];
  return collection([
    { type: "Feature", properties: {}, geometry: { type: "Polygon", coordinates } },
  ]);
}

/** Сколько точек экрана отводится на один объект вида, чтобы карта не рябила. */
const ROOM: Record<SiteKind, number> = {
  Settlement: 105 ** 2,
  Port: 60 ** 2,
  PowerPlant: 240 ** 2,
  Industry: 150 ** 2,
  Junction: 170 ** 2,
};

/** С какого масштаба видно объект. Крупные видны раньше, а густота на экране одинакова. */
export function firstZoom(sites: Site[], area: number): number[] {
  const from = new Array<number>(sites.length).fill(0);
  const weight = (site: Site) => site.people ?? site.powerMw ?? 0;
  for (const kind of Object.keys(ROOM) as SiteKind[]) {
    const order = sites.map((site, i) => ({ site, i })).filter(({ site }) => site.kind === kind);
    order.sort((a, b) => weight(b.site) - weight(a.site));
    order.forEach(({ i }, rank) => {
      from[i] = 16 - Math.log2(Math.sqrt(area / ((rank + 1) * ROOM[kind])));
    });
  }
  return from;
}

function sitePoints(map: BaseMap): Features {
  const area = map.columns * map.rows * map.cellM ** 2;
  const from = firstZoom(map.sites, area);
  const features = map.sites.map((site, id) => ({
    type: "Feature" as const,
    id,
    properties: {
      name: site.name,
      kind: site.kind,
      from: from[id]!,
      // Крупный город узнаётся по кружку и по размеру подписи.
      size: Math.round(Math.max(0, Math.min(6, Math.log10((site.people ?? 0) / 20_000) * 3.4))),
      weight: -(site.people ?? site.powerMw ?? 0),
    },
    geometry: { type: "Point" as const, coordinates: toMap(site.x, site.y) },
  }));
  return collection(features);
}

const absolute = (url: string) => new URL(url, location.href).href;
const face = (cyrillic: string, latin: string) => [
  { url: absolute(cyrillic), "unicode-range": ["U+0400-052F", "U+2116"] },
  { url: absolute(latin), "unicode-range": ["U+0000-03FF", "U+2000-2115", "U+2117-22FF"] },
];

const PLACE = ["Fira Sans Condensed Medium"];
const WATER = ["Fira Sans Condensed Italic"];

export function mapStyle(map: BaseMap): StyleSpecification {
  const [halfWidth, halfHeight] = [(map.columns * map.cellM) / 2, (map.rows * map.cellM) / 2];
  const onEdge = (x: number, y: number) =>
    Math.abs(Math.abs(x) - halfWidth) < map.cellM || Math.abs(Math.abs(y) - halfHeight) < map.cellM;
  const { borders, coast } = outlines(map.states, onEdge);
  const link = (kind: "Rail" | "Road") =>
    lines(map.links.filter((one) => one.kind === kind).map((one) => one.path));
  const lakes = map.lakes.flatMap((lake) =>
    polygons(lake.parts).map((polygon) => ({
      type: "Feature" as const,
      properties: {},
      geometry: { type: "Polygon" as const, coordinates: polygon.map(toLine) },
    })),
  );
  /** Название видно, когда названное занимает на экране хотя бы `points` точек и вмещает его. */
  const title = (name: string, { at, area }: Spot, points: number) => ({
    type: "Feature" as const,
    properties: { name, from: 16 - Math.log2(Math.sqrt(area / points)), weight: -area },
    geometry: { type: "Point" as const, coordinates: toMap(...at) },
  });
  const countries = map.states.map((state) => title(state.name, middle(state.rings), 14_000));
  const waters = map.lakes
    .filter((lake) => lake.name)
    .map((lake) => title(lake.name, widest(lake.parts), 1_500));
  const geojson = (data: Features) => ({ type: "geojson" as const, data, maxzoom: 12 });
  return {
    version: 8,
    "font-faces": {
      [PLACE[0]!]: face(placeFont, placeLatin),
      [WATER[0]!]: face(waterFont, waterLatin),
    },
    sources: {
      outside: geojson(outside(halfWidth, halfHeight)),
      frame: geojson(frame(halfWidth, halfHeight)),
      borders: geojson(lines(borders)),
      coast: geojson(lines(coast)),
      regions: geojson(named(map.regions)),
      lakes: geojson(collection(lakes)),
      rivers: geojson(named(map.rivers)),
      rail: geojson(link("Rail")),
      road: geojson(link("Road")),
      "lake-titles": geojson(collection(waters)),
      countries: geojson(collection(countries)),
      sites: geojson(sitePoints(map)),
      front: geojson(nothing),
      edges: geojson(nothing),
      base: geojson(nothing),
    },
    layers,
  };
}

/** Кто держит объект: синий, красный или серый, если линия сюда не доходит. */
const holder = [
  "match",
  ["to-string", ["feature-state", "control"]],
  ["1", "2"],
  tones.plus,
  ["-1", "-2"],
  tones.minus,
  "#6d777a",
];
/** Кусок линии виден, когда он длиннее четырёх точек экрана: короче от него остаётся клякса. */
const long = [">=", ["get", "km"], ["step", ["zoom"], 8, 6, 4, 7, 2, 8, 1, 9, 0.5, 10, 0]];
const contested = ["==", ["abs", ["coalesce", ["feature-state", "control"], 0]], 1];
const visible = (...kinds: SiteKind[]) => [
  "all",
  ["in", ["get", "kind"], ["literal", kinds]],
  [">=", ["+", ["zoom"], 0.5], ["get", "from"]],
];
/** Плавный рост толщины с масштабом. */
const grow = (...stops: number[]) => ["interpolate", ["exponential", 1.5], ["zoom"], ...stops];

const label = {
  "text-font": PLACE,
  "text-anchor": "left",
  "text-justify": "left",
  "text-max-width": 9,
  "text-line-height": 1.05,
  "symbol-sort-key": ["get", "weight"],
};
const halo = { "text-halo-color": "rgba(247, 249, 247, 0.9)", "text-halo-width": 1.4 };

const layers = [
  { id: "water", type: "background", paint: { "background-color": tones.water } },
  {
    id: "regions",
    type: "line",
    source: "regions",
    minzoom: 4.6,
    paint: {
      "line-color": tones.ink,
      "line-opacity": 0.32,
      "line-width": grow(5, 0.5, 9, 1.4),
      "line-dasharray": [4, 2.5],
    },
  },
  {
    id: "rivers",
    type: "line",
    source: "rivers",
    layout: { "line-join": "round", "line-cap": "round" },
    paint: { "line-color": tones.waterEdge, "line-width": grow(4, 0.7, 9, 3.4) },
  },
  { id: "lakes", type: "fill", source: "lakes", paint: { "fill-color": tones.water } },
  {
    id: "lake-shores",
    type: "line",
    source: "lakes",
    paint: { "line-color": tones.waterEdge, "line-width": grow(5, 0.5, 9, 1.2) },
  },
  {
    id: "road",
    type: "line",
    source: "road",
    minzoom: 5,
    layout: { "line-join": "round" },
    paint: {
      "line-color": "#6b675c",
      "line-opacity": ["interpolate", ["linear"], ["zoom"], 5, 0.18, 7, 0.42, 9, 0.6],
      "line-width": grow(5, 0.5, 9, 1.8),
    },
  },
  {
    id: "rail",
    type: "line",
    source: "rail",
    minzoom: 5,
    paint: {
      "line-color": tones.ink,
      "line-opacity": ["interpolate", ["linear"], ["zoom"], 5, 0.2, 7, 0.5, 9, 0.7],
      "line-width": grow(5, 0.5, 9, 1.3),
    },
  },
  {
    id: "rail-ties",
    type: "line",
    source: "rail",
    minzoom: 7,
    paint: {
      "line-color": tones.ink,
      "line-opacity": ["interpolate", ["linear"], ["zoom"], 7, 0, 8, 0.6],
      "line-width": grow(7, 3, 9, 5),
      "line-dasharray": [0.22, 1.6],
    },
  },
  {
    id: "coast",
    type: "line",
    source: "coast",
    paint: { "line-color": tones.waterEdge, "line-width": grow(4, 0.8, 9, 1.8) },
  },
  {
    id: "borders",
    type: "line",
    source: "borders",
    paint: {
      "line-color": tones.ink,
      "line-opacity": 0.75,
      "line-width": grow(4, 0.9, 9, 2.2),
      "line-dasharray": [6, 2, 1, 2],
    },
  },
  {
    id: "edges",
    type: "line",
    source: "edges",
    minzoom: 6,
    paint: { "line-color": tones.ink, "line-opacity": 0.45, "line-width": grow(6, 0.4, 9, 1) },
  },
  {
    id: "base",
    type: "line",
    source: "base",
    layout: { "line-join": "round" },
    paint: {
      "line-color": tones.ink,
      "line-width": grow(4, 1.2, 9, 2.4),
      "line-dasharray": [2.5, 1.8],
    },
  },
  // Линия фронта двухцветная, как на штабных картах: у каждой стороны свой край. Сторона «плюс»
  // всегда слева по ходу линии, а отрицательный сдвиг и есть сдвиг влево.
  {
    id: "front-casing",
    type: "line",
    source: "front",
    filter: long,
    layout: { "line-join": "round", "line-cap": "round" },
    paint: { "line-color": "#ffffff", "line-width": grow(4, 5, 9, 11) },
  },
  ...(["plus", "minus"] as const).map((side) => ({
    id: `front-${side}`,
    type: "line",
    source: "front",
    filter: long,
    layout: { "line-join": "round" },
    paint: {
      "line-color": tones[side],
      "line-width": grow(4, 1.5, 9, 3.4),
      "line-offset": grow(4, side === "plus" ? -0.9 : 0.9, 9, side === "plus" ? -2.1 : 2.1),
    },
  })),
  { id: "table", type: "fill", source: "outside", paint: { "fill-color": tones.table } },
  ...[
    { id: "frame-ink", width: 9, offset: 4.5, tone: tones.ink },
    { id: "frame-paper", width: 7, offset: 4.5, tone: tones.paper },
  ].map(({ id, width, offset, tone }) => ({
    id,
    type: "line",
    source: "frame",
    layout: { "line-cap": "square" },
    paint: { "line-color": tone, "line-width": width, "line-offset": offset },
  })),
  {
    id: "frame-steps",
    type: "line",
    source: "frame",
    filter: ["==", ["get", "dark"], 1],
    paint: { "line-color": tones.ink, "line-width": 3, "line-offset": 4.5 },
  },
  // Выбранный объект отмечен точкой и кольцом, даже если на этом масштабе он ещё скрыт.
  {
    id: "picked-dot",
    type: "circle",
    source: "sites",
    filter: ["==", ["id"], -1],
    paint: { "circle-radius": 3, "circle-color": holder },
  },
  {
    id: "junctions",
    type: "circle",
    source: "sites",
    minzoom: 7,
    filter: visible("Junction"),
    paint: {
      "circle-radius": grow(7, 1.6, 10, 3.4),
      "circle-color": "#ffffff",
      "circle-stroke-color": holder,
      "circle-stroke-width": 1.2,
    },
  },
  {
    id: "towns",
    type: "circle",
    source: "sites",
    filter: visible("Settlement"),
    paint: {
      "circle-radius": ["+", 2.4, ["*", 0.55, ["get", "size"]]],
      // У спорного города середина белая: сторона, что держала его последней, видна по краю.
      "circle-color": ["case", contested, "#ffffff", holder],
      "circle-stroke-color": ["case", contested, holder, "#ffffff"],
      "circle-stroke-width": ["case", contested, 2, 1.2],
    },
  },
  {
    id: "works",
    type: "symbol",
    source: "sites",
    minzoom: 5.5,
    filter: visible("Port", "PowerPlant", "Industry"),
    layout: {
      "icon-image": ["get", "kind"],
      "icon-size": 0.5,
      "icon-allow-overlap": true,
      "text-field": ["step", ["zoom"], "", 8, ["get", "name"]],
      "text-size": 12,
      "text-offset": [0.9, 0],
      "text-optional": true,
      ...label,
    },
    paint: {
      "icon-color": holder,
      "icon-halo-color": "#ffffff",
      "icon-halo-width": 1.5,
      "text-color": tones.ink,
      ...halo,
    },
  },
  {
    id: "lake-names",
    type: "symbol",
    source: "lake-titles",
    filter: [">=", ["+", ["zoom"], 0.5], ["get", "from"]],
    layout: {
      "text-field": ["get", "name"],
      "text-font": WATER,
      "text-size": 13,
      "text-max-width": 7,
      "symbol-sort-key": ["get", "weight"],
    },
    paint: { "text-color": tones.waterName, "text-halo-color": tones.water, "text-halo-width": 1.2 },
  },
  {
    id: "river-names",
    type: "symbol",
    source: "rivers",
    minzoom: 6,
    layout: {
      "symbol-placement": "line",
      "symbol-spacing": 420,
      "text-field": ["get", "name"],
      "text-font": WATER,
      "text-size": 13,
      "text-letter-spacing": 0.06,
      "text-offset": [0, -0.7],
    },
    paint: { "text-color": tones.waterName, ...halo },
  },
  {
    id: "town-names",
    type: "symbol",
    source: "sites",
    filter: visible("Settlement"),
    layout: {
      ...label,
      "text-field": ["get", "name"],
      "text-size": ["+", 11.5, ["*", 0.75, ["get", "size"]]],
      "text-variable-anchor": ["left", "right", "top", "bottom"],
      "text-radial-offset": 0.62,
    },
    paint: { "text-color": tones.ink, ...halo },
  },
  {
    id: "junction-names",
    type: "symbol",
    source: "sites",
    minzoom: 9,
    filter: visible("Junction"),
    layout: { ...label, "text-field": ["get", "name"], "text-size": 11, "text-offset": [0.7, 0] },
    paint: { "text-color": "#46545b", ...halo },
  },
  {
    id: "picked",
    type: "circle",
    source: "sites",
    filter: ["==", ["id"], -1],
    paint: {
      "circle-radius": 13,
      "circle-color": "rgba(0, 0, 0, 0)",
      "circle-stroke-color": tones.ink,
      "circle-stroke-width": 2.2,
    },
  },
  {
    id: "country-names",
    type: "symbol",
    source: "countries",
    maxzoom: 7,
    filter: [">=", ["+", ["zoom"], 0.5], ["get", "from"]],
    layout: {
      "text-field": ["get", "name"],
      "text-font": PLACE,
      "text-size": grow(3.5, 14, 6, 26),
      "text-letter-spacing": 0.22,
      "text-max-width": 8,
    },
    paint: { "text-color": tones.ink, "text-opacity": 0.5, ...halo, "text-halo-width": 0.8 },
  },
] as unknown as LayerSpecification[];
