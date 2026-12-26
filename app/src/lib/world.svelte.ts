/** Открытый мир: показанный день, день сравнения, воспроизведение и счёт. */
import * as desk from "./desk";
import type { BaseMap, Control, Day, DayView, MapEvent, WorldInfo } from "./desk";
import { sentence } from "./format";

export const SPEEDS = [1, 3, 10, 30] as const;

/** Дольше этого карта не отдыхает: рисовать долго она могла и потому, что её двигал человек. */
const LONGEST_REST = 1000;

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

  /** Какой день и день сравнения просили последними. Пока ответ в пути, показаны ещё прежние. */
  #date: Day;
  #since: Day;
  #loading: Promise<void> | null = null;
  #drawing = $state(false);
  /** Когда карта начала рисовать. */
  #began: number | null = null;
  /** До этого времени карта отдыхает от счёта. */
  #rest = 0;
  /** Номер показа. По нему показ, ждавший своего срока, узнаёт, что после паузы начат новый. */
  #run = 0;

  private constructor(info: WorldInfo, map: BaseMap, heights: Int16Array, day: DayView) {
    [this.name, this.first, this.last] = [info.name, info.first, info.last];
    [this.map, this.heights] = [map, heights];
    [this.day, this.base, this.opening] = [day, day, day.control];
    this.#date = this.#since = day.date;
  }

  static async load(info: WorldInfo): Promise<World> {
    const map = await desk.baseMap();
    const heights = await desk.relief();
    const world = new World(info, map, heights, await desk.day(info.first, info.first));
    await world.#read(info.first, info.last);
    await world.show(info.last);
    return world;
  }

  /** Карта ещё рисует то, что ей показали, или движется. Сообщает об этом она сама. */
  get drawing(): boolean {
    return this.#drawing;
  }

  set drawing(busy: boolean) {
    const now = performance.now();
    if (busy) this.#began ??= now;
    else if (this.#began !== null) {
      this.#rest = now + Math.min(now - this.#began, LONGEST_REST);
      this.#began = null;
    }
    this.#drawing = busy;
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
    this.#date = Math.min(Math.max(Math.round(date), this.first), this.last);
    return this.#refresh();
  }

  /** Делает днём сравнения показанный день или первый день мира. */
  compare(date: Day): Promise<void> {
    this.#since = date;
    return this.#refresh();
  }

  /** Отказ программы виден на экране, а не теряется. */
  async #attempt(work: () => Promise<void>): Promise<void> {
    try {
      await work();
    } catch (error) {
      this.pause();
      this.problem = sentence(String(error));
      [this.#date, this.#since] = [this.day.date, this.base.date];
    }
  }

  #outdated(): boolean {
    return this.#date !== this.day.date || this.#since !== this.base.date;
  }

  #refresh(): Promise<void> {
    this.#loading ??= this.#attempt(() => this.#load()).then(() => {
      this.#loading = null;
      // Просьба могла прийти, когда чтение уже закончилось.
      if (this.#outdated()) return this.#refresh();
    });
    return this.#loading;
  }

  /** Показанный день и день сравнения меняются вместе: перемены посчитаны именно между ними. */
  async #load(): Promise<void> {
    while (this.#outdated()) {
      const [date, since] = [this.#date, this.#since];
      const base = since === this.base.date ? this.base : await desk.day(since, since);
      const day = date === since ? base : await desk.day(date, since);
      [this.day, this.base] = [day, base];
    }
  }

  async play(): Promise<void> {
    if (this.playing) return;
    this.playing = true;
    const run = ++this.#run;
    const going = () => this.playing && this.#run === run;
    // Нажатие в последний день повторяет всё с начала.
    if (this.day.date === this.last) await this.show(this.first);
    let due = performance.now();
    while (going() && this.day.date < this.last) {
      const interval = 1000 / this.speed;
      due += interval;
      await sleep(due - performance.now());
      // Если показ не успевает, дни пропускаются: скорость времени важнее каждого кадра.
      const late = Math.max(0, Math.floor((performance.now() - due) / interval));
      due += late * interval;
      if (going()) await this.show(this.day.date + 1 + late);
    }
    if (this.#run === run) this.playing = false;
  }

  pause(): void {
    this.playing = false;
  }

  /**
   * Считает мир дальше. Новые дни показывает, пока человек смотрит на последний.
   *
   * Без видеокарты карту рисует тот же процессор, который считает дни. Поэтому счёт её не ждёт, а
   * новый день она получает, когда отдохнёт столько же, сколько рисовала прежний.
   */
  async count(days: number): Promise<void> {
    if (this.goal !== null) return;
    this.pause();
    this.problem = null;
    this.stopping = false;
    const goal = this.last + days;
    this.goal = goal;
    await this.#attempt(async () => {
      // День, на котором счёт оставил карту. Если человек ушёл с него, счёт карту не трогает.
      let followed = this.last;
      const follow = async () => {
        if (this.#date === followed) await this.show((followed = this.last));
      };
      while (!this.stopping && this.last < goal) {
        const known = this.last;
        const last = await desk.advance(goal);
        await this.#read(known + 1, last);
        // Человек вернулся к последнему дню.
        if (this.#date === known) followed = known;
        if (!this.#drawing && performance.now() >= this.#rest) await follow();
      }
      await follow();
    });
    this.goal = null;
  }

  /** Останавливает счёт после текущего куска. Посчитанные дни уже записаны. */
  stop(): void {
    this.stopping = true;
  }
}
