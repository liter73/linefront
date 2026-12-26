/** Открытый мир: показанный день, день сравнения, воспроизведение и счёт. */
import * as desk from "./desk";
import type { BaseMap, Control, Day, DayView, MapEvent, WorldInfo } from "./desk";
import { sentence } from "./format";

export const SPEEDS = [1, 3, 10, 30] as const;

const sleep = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

export class World {
  readonly name: string;
  readonly map: BaseMap;
  readonly heights: Int16Array;
  readonly first: Day;
  /** Кто держал объекты в первый день. */
  readonly opening: readonly Control[];
  /** Последний посчитанный день. */
  last = $state(0);
  day = $state.raw() as DayView;
  /** День сравнения: от него считаются перемены. */
  base = $state.raw() as DayView;
  /** Сколько км² сторона «плюс» получила к концу каждого дня, начиная с первого. */
  gained = $state.raw<number[]>([]);
  events = $state.raw<MapEvent[]>([]);
  site = $state<number | null>(null);
  playing = $state(false);
  speed = $state<number>(10);
  /** До какого дня идёт счёт. */
  goal = $state<Day | null>(null);
  /** Просили остановиться, но последний кусок ещё считается. */
  stopping = $state(false);
  problem = $state<string | null>(null);

  #wanted: Day | null = null;
  #loading: Promise<void> | null = null;

  private constructor(info: WorldInfo, map: BaseMap, heights: Int16Array, day: DayView) {
    [this.name, this.first, this.last] = [info.name, info.first, info.last];
    [this.map, this.heights] = [map, heights];
    [this.day, this.base, this.opening] = [day, day, day.control];
  }

  static async load(info: WorldInfo): Promise<World> {
    const map = await desk.baseMap();
    const heights = await desk.relief();
    const world = new World(info, map, heights, await desk.day(info.first, info.first));
    await world.#read(info.first, info.last);
    await world.show(info.last);
    return world;
  }

  /** Дочитывает площади и события за новые дни. */
  async #read(from: Day, to: Day): Promise<void> {
    const { gained, events } = await desk.history(from, to);
    let sum = this.gained.at(-1) ?? 0;
    this.gained = this.gained.concat(gained.map((km2) => (sum += km2)));
    this.events = this.events.concat(events);
    this.last = to;
  }

  /** Показывает день. Если просьбы идут быстрее ответов, промежуточные дни пропускаются. */
  show(date: Day): Promise<void> {
    this.#wanted = Math.min(Math.max(Math.round(date), this.first), this.last);
    this.#loading ??= this.#attempt(() => this.#load()).finally(() => (this.#loading = null));
    return this.#loading;
  }

  /** Отказ программы виден на экране, а не теряется. */
  async #attempt(work: () => Promise<void>): Promise<void> {
    try {
      await work();
    } catch (error) {
      this.pause();
      this.problem = sentence(String(error));
    }
  }

  async #load(): Promise<void> {
    while (this.#wanted !== null) {
      const next = this.#wanted;
      this.#wanted = null;
      if (next !== this.day.date) this.day = await desk.day(next, this.base.date);
    }
  }

  /** Делает днём сравнения показанный день или первый день мира. */
  async compare(date: Day): Promise<void> {
    await this.#loading;
    await this.#attempt(async () => {
      const base = await desk.day(date, date);
      const { date: shown } = this.day;
      this.day = shown === date ? base : await desk.day(shown, date);
      this.base = base;
    });
  }

  async play(): Promise<void> {
    if (this.playing) return;
    this.playing = true;
    // Нажатие в последний день повторяет всё с начала.
    if (this.day.date === this.last) await this.show(this.first);
    let due = performance.now();
    while (this.playing && this.day.date < this.last) {
      const interval = 1000 / this.speed;
      due += interval;
      await sleep(due - performance.now());
      // Если показ не успевает, дни пропускаются: скорость времени важнее каждого кадра.
      const late = Math.max(0, Math.floor((performance.now() - due) / interval));
      due += late * interval;
      if (this.playing) await this.show(this.day.date + 1 + late);
    }
    this.playing = false;
  }

  pause(): void {
    this.playing = false;
  }

  /** Считает мир дальше, показывая каждый посчитанный кусок. */
  async count(days: number): Promise<void> {
    if (this.goal !== null) return;
    this.pause();
    this.problem = null;
    this.stopping = false;
    const goal = this.last + days;
    this.goal = goal;
    await this.#attempt(async () => {
      while (!this.stopping && this.last < goal) {
        const following = this.day.date === this.last;
        const last = await desk.advance(goal);
        await this.#read(this.last + 1, last);
        if (following) await this.show(last);
      }
    });
    this.goal = null;
  }

  /** Останавливает счёт после текущего куска. Посчитанные дни уже записаны. */
  stop(): void {
    this.stopping = true;
  }
}
