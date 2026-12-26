import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { DayView } from "./desk";
import { World } from "./world.svelte";

/** Программа, которая отвечает через десять миллисекунд, а считает по пять дней за раз. */
const program = vi.hoisted(() => ({ last: 0, broken: null as number | null }));

vi.mock("./desk", () => {
  const reply = async <T>(value: () => T) => {
    await new Promise((done) => setTimeout(done, 10));
    return value();
  };
  return {
    baseMap: () => reply(() => ({ sites: [], speeds: [] })),
    relief: () => reply(() => new Int16Array()),
    history: (from: number, to: number) =>
      reply(() => ({ first: from, gained: Array(to - from + 1).fill(1), contested: [], events: [] })),
    advance: (goal: number) => reply(() => (program.last = Math.min(program.last + 5, goal))),
    day: (date: number, since: number) =>
      reply(() => {
        if (date === program.broken) throw "этот день повреждён";
        return { date, since, control: [] };
      }),
  };
});

const FIRST = 100;
/** За какой срок посчитаны перемены показанного дня. */
const since = (world: World) => (world.day as DayView & { since: number }).since;

async function world(last: number): Promise<World> {
  program.last = last;
  const loading = World.load({ path: "", name: "Мир", first: FIRST, last });
  await vi.advanceTimersByTimeAsync(100);
  return loading;
}

beforeEach(() => {
  vi.useFakeTimers();
  program.broken = null;
});
afterEach(() => vi.useRealTimers());

test("перемены всегда посчитаны от того дня, который назван днём сравнения", async () => {
  const open = await world(FIRST + 300);
  await Promise.all([open.show(FIRST), vi.advanceTimersByTimeAsync(20)]);
  open.speed = 30;
  open.play();
  for (let ms = 0; ms < 2000; ms++) {
    if (ms % 97 === 50) open.compare(open.day.date);
    await vi.advanceTimersByTimeAsync(1);
    expect(since(open), `${ms} мс`).toBe(open.base.date);
  }
  expect(open.base.date, "день сравнения менялся").toBeGreaterThan(FIRST + 30);
  open.pause();
});

test("счёт показывает новые дни, пока смотрят на последний, и не мешает смотреть прежние", async () => {
  // Просьба приходит, пока программа считает, отдаёт историю или читает день.
  for (const ms of [200, 205, 215, 225]) {
    const open = await world(FIRST + 20);
    open.count(100);
    await vi.advanceTimersByTimeAsync(ms);
    expect(open.last - open.day.date, "отстаёт не больше чем на кусок").toBeLessThanOrEqual(5);
    open.show(FIRST + 7);
    await vi.advanceTimersByTimeAsync(3000);
    expect(open.last).toBe(FIRST + 120);
    expect(open.day.date, `${ms} мс`).toBe(FIRST + 7);
  }
});

test("карта отдыхает от счёта столько же, сколько рисовала", async () => {
  const open = await world(FIRST + 20);
  // Карта рисует каждый показанный день 100 мс, как на компьютере без видеокарты.
  const drawings: { from: number; to: number }[] = [];
  let shown = open.day;
  const pass = async (ms: number) => {
    for (; ms > 0; ms--) {
      await vi.advanceTimersByTimeAsync(1);
      const now = performance.now();
      if (open.day !== shown) {
        shown = open.day;
        open.drawing = true;
        drawings.push({ from: now, to: now + 100 });
      }
      if (drawings.at(-1)?.to === now) open.drawing = false;
    }
  };
  let counted = Infinity;
  const started = performance.now();
  open.count(200).then(() => (counted = performance.now() - started));
  await pass(1500);

  // Сорок кусков по 20 мс, остальное заняли сами показы.
  expect(counted).toBeLessThan(40 * 20 + drawings.length * 10 + 1);
  expect(drawings.length, "линия движется и во время счёта").toBeGreaterThan(3);
  // Последний день показан сразу, поэтому перед ним отдыха может не быть.
  drawings.slice(1, -1).forEach(({ from }, i) => expect(from - drawings[i]!.to).toBeGreaterThanOrEqual(100));
  expect([open.last, open.day.date]).toEqual([FIRST + 220, FIRST + 220]);
});

test("после долгого движения карты новые дни появляются скоро", async () => {
  const open = await world(FIRST + 20);
  open.drawing = true;
  open.count(2000);
  await vi.advanceTimersByTimeAsync(5000);
  expect(open.last).toBeGreaterThan(FIRST + 1000);
  expect(open.day.date, "пока карта занята, она на прежнем дне").toBe(FIRST + 20);
  open.drawing = false;
  await vi.advanceTimersByTimeAsync(1100);
  expect(open.last - open.day.date).toBeLessThan(60);
  open.stop();
});

test("вернувшись к последнему дню, снова видишь счёт", async () => {
  const open = await world(FIRST + 20);
  open.drawing = true;
  open.count(1000);
  await vi.advanceTimersByTimeAsync(500);
  open.show(FIRST + 7);
  await vi.advanceTimersByTimeAsync(500);
  open.show(open.last);
  await vi.advanceTimersByTimeAsync(500);
  open.drawing = false;
  await vi.advanceTimersByTimeAsync(1100);
  expect(open.last - open.day.date).toBeLessThan(60);
  open.stop();
});

test("после короткой паузы показ идёт с прежней скоростью", async () => {
  const open = await world(FIRST + 300);
  await Promise.all([open.show(FIRST), vi.advanceTimersByTimeAsync(20)]);
  open.speed = 1;
  open.play();
  await vi.advanceTimersByTimeAsync(300);
  open.pause();
  open.play();
  await vi.advanceTimersByTimeAsync(5500);
  expect(open.day.date).toBe(FIRST + 5);
  open.pause();
});

test("после повреждённого дня остальные открываются", async () => {
  const open = await world(FIRST + 20);
  program.broken = FIRST + 4;
  open.compare(FIRST + 4);
  await vi.advanceTimersByTimeAsync(50);
  expect(open.problem).toBe("Этот день повреждён");
  expect([open.day.date, open.base.date]).toEqual([FIRST + 20, FIRST]);
  open.show(FIRST + 5);
  await vi.advanceTimersByTimeAsync(50);
  expect([open.day.date, open.base.date]).toEqual([FIRST + 5, FIRST]);
});
