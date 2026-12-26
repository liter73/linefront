<script lang="ts">
  import type { World } from "../lib/world.svelte";
  import { SPEEDS } from "../lib/world.svelte";
  import { days, longDate, number } from "../lib/format";
  import { change } from "../lib/sites";
  import { dayAt, marks, profile, scaleOf, steps, xOf } from "../lib/timeline";

  let { world }: { world: World } = $props();

  // Высоты частей ленты: профиль перемен, отметки событий, рамка, подписи.
  const PROFILE = { top: 8, bottom: 52 };
  const BAND = { top: 62, height: 9 };
  const HEIGHT = 94;

  let width = $state(600);
  let hover = $state<number | null>(null);
  let dragging = false;

  const scale = $derived(scaleOf(world.first, world.last, world.goal, width));
  const x = (day: number) => xOf(scale, day);
  const band = $derived(steps(scale));
  const taken = $derived(marks(world.events));
  const line = $derived(profile(scale, world.gained));
  const top = $derived(Math.max(0, ...line.map((point) => point.km2)));
  const bottom = $derived(Math.min(0, ...line.map((point) => point.km2)));
  const moved = $derived(top - bottom >= 1);
  const y = (km2: number) =>
    PROFILE.top + ((top - km2) / (top - bottom || 1)) * (PROFILE.bottom - PROFILE.top);
  const zero = $derived(moved ? y(0) : PROFILE.bottom);
  const path = $derived(
    line.map(({ day, km2 }, i) => `${i ? "L" : "M"}${x(day).toFixed(1)} ${y(km2).toFixed(1)}`).join(""),
  );
  const area = $derived(`${path}L${x(world.last).toFixed(1)} ${zero}L0 ${zero}Z`);

  const hint = $derived.by(() => {
    if (hover === null) return null;
    const day = Math.min(Math.max(hover, world.first), world.last);
    const km2 = world.gained[day - world.first] ?? 0;
    const near = Math.ceil((scale.end - scale.first) / width);
    const happened = world.events.filter((event) => Math.abs(event.date - day) <= near).slice(0, 3);
    return { day, km2, happened };
  });

  function at(event: PointerEvent): number {
    const box = (event.currentTarget as Element).getBoundingClientRect();
    return dayAt(scale, event.clientX - box.left);
  }

  function press(event: PointerEvent) {
    if (event.button !== 0) return;
    (event.currentTarget as Element).setPointerCapture(event.pointerId);
    dragging = true;
    world.pause();
    world.show(at(event));
  }

  function move(event: PointerEvent) {
    hover = at(event);
    if (dragging) world.show(hover);
  }

  function key(event: KeyboardEvent) {
    const { date } = world.day;
    const to = {
      ArrowLeft: date - 1,
      ArrowDown: date - 1,
      ArrowRight: date + 1,
      ArrowUp: date + 1,
      PageDown: date - 30,
      PageUp: date + 30,
      Home: world.first,
      End: world.last,
    }[event.key];
    if (to === undefined) return;
    event.preventDefault();
    world.pause();
    world.show(to);
  }
</script>

<div class="strip">
  <div class="play">
    <button
      class="round"
      onclick={() => (world.playing ? world.pause() : world.play())}
      disabled={world.first === world.last || world.goal !== null}
      aria-label={world.playing ? "Остановить показ" : "Показать день за днём"}
      title={world.playing ? "Остановить показ (пробел)" : "Показать день за днём (пробел)"}
    >
      <svg viewBox="0 0 20 20" aria-hidden="true">
        {#if world.playing}
          <path d="M5 4h3.4v12H5zM11.6 4H15v12h-3.4z" />
        {:else}
          <path d="M6 3.5v13l10.5-6.5z" />
        {/if}
      </svg>
    </button>
    <label>
      <span class="hidden">Скорость показа</span>
      <select bind:value={world.speed}>
        {#each SPEEDS as speed (speed)}
          <option value={speed}>{days(speed)} в секунду</option>
        {/each}
      </select>
    </label>
  </div>

  <!-- svelte-ignore a11y_no_noninteractive_tabindex (это ползунок, роль slider его и описывает) -->
  <div
    class="ruler"
    bind:clientWidth={width}
    role="slider"
    tabindex="0"
    aria-label="Показанный день"
    aria-valuemin={world.first}
    aria-valuemax={world.last}
    aria-valuenow={world.day.date}
    aria-valuetext={longDate(world.day.date)}
    onpointerdown={press}
    onpointermove={move}
    onpointerup={() => (dragging = false)}
    onpointercancel={() => (dragging = false)}
    onpointerleave={() => (hover = null)}
    onkeydown={key}
  >
    <svg {width} height={HEIGHT} aria-hidden="true">
      <!-- Период сравнения -->
      {#if world.base.date < world.day.date}
        <rect
          class="period"
          x={x(world.base.date)}
          y={PROFILE.top - 4}
          width={x(world.day.date) - x(world.base.date)}
          height={BAND.top - PROFILE.top + 4}
        />
      {/if}

      <!-- Профиль перемен: выше нуля прибавила одна сторона, ниже нуля другая -->
      {#if moved}
        <!-- Пока ничего не менялось, профиль лежит на нуле и не принадлежит ни одной стороне -->
        <clipPath id="above"><rect x="0" y="0" {width} height={Math.max(zero - 1, 0)} /></clipPath>
        <clipPath id="below"><rect x="0" y={zero + 1} {width} height={HEIGHT} /></clipPath>
        <line class="zero" x1="0" x2={x(world.last)} y1={zero} y2={zero} />
        {#each ["plus", "minus"] as const as side (side)}
          <g class={side} clip-path={`url(#${side === "plus" ? "above" : "below"})`}>
            <path class="wash" d={area} />
            <path class="line" d={path} />
          </g>
        {/each}
      {/if}

      {#each taken as mark (`${mark.day}${mark.side}`)}
        <rect
          class={`mark ${mark.side}`}
          x={x(mark.day) - 1}
          y={mark.side === "plus" ? BAND.top - 9 : BAND.top - 5}
          width="2"
          height="4"
        />
      {/each}

      <!-- Рамка листа: месяцы чередуются, как километры на полях карты -->
      <rect class="blank" x="0.5" y={BAND.top + 0.5} width={width - 1} height={BAND.height - 1} />
      <rect class="edge" x="0" y={BAND.top} width={Math.max(x(world.last), 2)} height={BAND.height} />
      <rect
        class="inner"
        x="1"
        y={BAND.top + 1}
        width={Math.max(x(world.last) - 2, 0)}
        height={BAND.height - 2}
      />
      {#each band as step (step.from)}
        {#if step.dark && step.from < world.last}
          <rect
            class="edge"
            x={x(step.from)}
            y={BAND.top + 3}
            width={x(Math.min(step.to, world.last)) - x(step.from)}
            height={BAND.height - 6}
          />
        {/if}
        {#if step.label}
          <text class={{ strong: step.strong }} x={x(step.from)} y={HEIGHT - 8}>{step.label}</text>
        {/if}
      {/each}

      {#if world.base.date !== world.day.date}
        <!-- Флажок дня сравнения -->
        <path
          class="flag"
          d={`M${x(world.base.date)} ${BAND.top + BAND.height}V${PROFILE.top - 6}h9l-3 4 3 4h-9`}
        />
      {/if}
      <g class="now" transform={`translate(${x(world.day.date)} 0)`}>
        <line y1="2" y2={BAND.top} />
        <rect x="-5.500" y={BAND.top - 4.5} width="11" height={BAND.height + 9} rx="2" />
      </g>
    </svg>

    {#if hint}
      <div class="hint" style:left={`${Math.min(Math.max(x(hint.day), 90), width - 90)}px`}>
        <strong>{longDate(hint.day)}</strong>
        {#if Math.abs(hint.km2) >= 1}
          <span>
            {number(Math.abs(hint.km2))} км² прибавила сторона «{world.map.sides[hint.km2 > 0 ? 0 : 1]}»
          </span>
        {/if}
        {#each hint.happened as event, i (i)}
          <span>
            {event.site === null ? "" : `${world.map.sites[event.site]!.name}. `}{change(world.map, event)}
          </span>
        {/each}
      </div>
    {/if}
  </div>

  <div class="count">
    {#if world.goal !== null}
      <p aria-live="polite">
        Считаю: {longDate(world.last)}<br />
        <span>осталось {days(world.goal - world.last)}</span>
      </p>
      <button onclick={() => world.stop()} disabled={world.stopping}>Остановить счёт</button>
    {:else}
      <p id="count-title">Посчитать дальше</p>
      <div class="choices" role="group" aria-labelledby="count-title">
        <button onclick={() => world.count(30)}>30 дней</button>
        <button onclick={() => world.count(90)}>90 дней</button>
        <button onclick={() => world.count(365)}>Год</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .strip {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: 22px;
    padding: 6px 18px 4px;
    background: var(--paper);
    border-top: 1px solid var(--ink);
  }

  .play {
    display: grid;
    justify-items: start;
    gap: 8px;
  }

  .round {
    width: 44px;
    height: 44px;
    padding: 0;
    border-radius: 50%;
    background: var(--ink);
    color: var(--paper);
    display: grid;
    place-items: center;

    & svg {
      width: 20px;
      fill: currentColor;
    }
  }

  select {
    font-size: 13px;
  }

  .ruler {
    position: relative;
    height: 94px;
    cursor: ew-resize;
    touch-action: none;
  }

  svg {
    display: block;
    overflow: visible;
  }

  .period {
    fill: var(--land);
  }

  .zero {
    stroke: var(--rule);
  }

  .line {
    fill: none;
    stroke-width: 2;
    stroke-linejoin: round;
  }

  .wash {
    opacity: 0.16;
  }

  .plus {
    fill: var(--plus);
    & .line {
      stroke: var(--plus);
    }
  }

  .minus {
    fill: var(--minus);
    & .line {
      stroke: var(--minus);
    }
  }

  .blank {
    fill: none;
    stroke: var(--rule);
    stroke-dasharray: 3 3;
  }

  .edge {
    fill: var(--ink);
  }

  .inner {
    fill: var(--paper);
  }

  text {
    font: 500 13px var(--narrow);
    fill: var(--soft);

    &.strong {
      fill: var(--ink);
    }
  }

  .flag {
    fill: var(--ink);
    stroke: var(--ink);
    stroke-width: 1.5;
    stroke-linejoin: round;
  }

  .now {
    & line {
      stroke: var(--ink);
      stroke-width: 1.5;
    }
    & rect {
      fill: var(--mark);
      stroke: var(--ink);
      stroke-width: 1.2;
    }
  }

  .hint {
    position: absolute;
    bottom: 100%;
    translate: -50% 0;
    width: max-content;
    max-width: 300px;
    display: grid;
    gap: 2px;
    padding: 7px 10px;
    background: var(--ink);
    color: var(--paper);
    font-size: 13px;
    line-height: 1.35;
    border-radius: 3px;
    pointer-events: none;
    z-index: 3;
  }

  .count {
    display: grid;
    gap: 7px;
    width: 224px;

    & p {
      margin: 0;
      font-size: 14px;
      line-height: 1.35;
    }
    & span {
      color: var(--soft);
    }
  }

  .choices {
    display: grid;
    grid-template-columns: repeat(3, auto);
    gap: 6px;
  }

  .hidden {
    position: absolute;
    clip-path: inset(50%);
  }
</style>
