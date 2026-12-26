/** Просьбы к программе и её ответы. Всё считает и хранит она, окно только показывает. */
import { invoke } from "@tauri-apps/api/core";

/** День: число дней от 1 января 1970 года. */
export type Day = number;
/** Линия в метрах от центра карты: x, y, x, y… */
export type Path = number[];
export type SiteKind = "Settlement" | "Junction" | "Port" | "PowerPlant" | "Industry";

export interface ScenarioInfo {
  key: string;
  name: string;
  start: Day;
}

export interface WorldInfo {
  path: string;
  name: string;
  first: Day;
  last: Day;
}

export interface SavedWorld {
  path: string;
  name: string;
  last: Day | null;
  problem: string | null;
  changed: number;
}

export interface State {
  name: string;
  /** 1 и −1 у воюющих сторон, 0 у страны, куда линия не заходит. */
  side: -1 | 0 | 1;
  /** Страна не воюет, но пустила войска стороны. */
  access: boolean;
  rings: Path[];
}

export interface Shape {
  name: string;
  parts: Path[];
}

export interface Link {
  kind: "Rail" | "Road";
  path: Path;
}

export interface Site {
  name: string;
  kind: SiteKind;
  state: number;
  x: number;
  y: number;
  people: number | null;
  powerMw: number | null;
}

export interface SourceInfo {
  table: string;
  source: string;
  as_of: string;
  license: string;
  confidence: "confirmed" | "estimated" | "assumption";
}

export interface BaseMap {
  columns: number;
  rows: number;
  cellM: number;
  sides: [string, string];
  states: State[];
  regions: Shape[];
  lakes: Shape[];
  rivers: Shape[];
  links: Link[];
  sites: Site[];
  speeds: string[];
  stillness: string | null;
  sources: SourceInfo[];
}

/** 2 и −2: сторона держит объект уверенно, 1 и −1: он спорный, 0: линия сюда не доходит. */
export type Control = -2 | -1 | 0 | 1 | 2;

export interface DayInfo {
  date: Day;
  line: Path[];
  edges: [Path[], Path[]];
  lengthKm: number;
  contested: number;
  areas: { state: number; plus: number; minus: number }[];
  control: Control[];
  gains: { speed: number; km2: number }[];
}

export interface DayView extends DayInfo {
  /** Поле контроля, байт на клетку, рядами с севера на юг. */
  field: Uint8Array;
}

export interface MapEvent {
  date: Day;
  site: number | null;
  change: "Contested" | "Plus" | "Minus" | "Edge";
  causes: number[];
}

export interface History {
  first: Day;
  gained: number[];
  contested: number[];
  events: MapEvent[];
}

type Request =
  | { command: "scenarios" | "worlds" | "close" | "baseMap" | "relief" }
  | { command: "create"; scenario: string }
  | { command: "open"; path: string }
  | { command: "day"; date: Day; since: Day }
  | { command: "history"; from: Day; to: Day }
  | { command: "advance"; until: Day };

const utf8 = new TextDecoder();

const ask = (request: Request) => invoke<ArrayBuffer>("ask", { request });

async function json<T>(request: Request): Promise<T> {
  return JSON.parse(utf8.decode(await ask(request))) as T;
}

export const scenarios = () => json<ScenarioInfo[]>({ command: "scenarios" });
export const worlds = () => json<SavedWorld[]>({ command: "worlds" });
export const create = (scenario: string) => json<WorldInfo>({ command: "create", scenario });
export const open = (path: string) => json<WorldInfo>({ command: "open", path });
/** Закрывает мир, чтобы его файл можно было удалить или перенести. */
export const close = () => json<null>({ command: "close" });
export const baseMap = () => json<BaseMap>({ command: "baseMap" });
export const history = (from: Day, to: Day) => json<History>({ command: "history", from, to });
/** Считает часть дней до `until` и отвечает последним посчитанным. */
export const advance = (until: Day) => json<Day>({ command: "advance", until });
export const showFolder = () => invoke<void>("show_folder");

/** Высоты клеток в метрах. Пусто, если у карты нет рельефа. */
export const relief = async () => new Int16Array(await ask({ command: "relief" }));

export async function day(date: Day, since: Day): Promise<DayView> {
  const answer = await ask({ command: "day", date, since });
  const length = new DataView(answer).getUint32(0, true);
  const info = JSON.parse(utf8.decode(new Uint8Array(answer, 4, length))) as DayInfo;
  return { ...info, field: new Uint8Array(answer, 4 + length) };
}
