<script lang="ts">
  import type { MapEvent } from "../lib/desk";
  import type { World } from "../lib/world.svelte";
  import { longDate, monthName, dateParts, number, weekday } from "../lib/format";
  import { change } from "../lib/sites";
  import Sign from "./Sign.svelte";

  let { world, onpick }: { world: World; onpick: (site: number) => void } = $props();

  const EVENTS = 40;
  const map = $derived(world.map);
  const day = $derived(world.day);
  const base = $derived(world.base);
  const total = $derived(day.gains.reduce((sum, gain) => sum + gain.km2, 0));
  const winner = $derived(total < 0 ? 1 : 0);
  /** Вклад показан в пользу той же стороны, поэтому помощь ей всегда со знаком плюс. */
  const signed = (km2: number) => {
    const value = Math.round(winner === 1 ? -km2 : km2);
    return value > 0 ? `+${number(value)}` : number(value);
  };
  const period = $derived(
    world.events.filter((event) => event.date > base.date && event.date <= day.date).reverse(),
  );
  const guests = $derived(map.states.filter((state) => state.access));
  const brief = (event: MapEvent) => `${dateParts(event.date).day} ${monthName(event.date)}`;
</script>

<section class="date">
  <h1>{longDate(day.date)}</h1>
  <p>{weekday(day.date)}, {day.date === world.first ? "исходный день" : `${number(day.date - world.first)}-й день мира`}</p>
  <div class="steps">
    <button
      onclick={() => world.show(day.date - 1)}
      disabled={day.date === world.first}
      aria-label="Предыдущий день"
      title="Предыдущий день"><svg viewBox="0 0 12 12"><path d="M8.500 1.500 4 6l4.500 4.500" /></svg></button
    >
    <button
      onclick={() => world.show(day.date + 1)}
      disabled={day.date === world.last}
      aria-label="Следующий день"
      title="Следующий день"><svg viewBox="0 0 12 12"><path d="M3.500 1.500 8 6l-4.500 4.500" /></svg></button
    >
  </div>
</section>

<section>
  <table>
    <caption>Кто сколько занимает на карте, км²</caption>
    <thead>
      <tr>
        <td></td>
        <th scope="col"><Sign kind="plus" />{map.sides[0]}</th>
        <th scope="col"><Sign kind="minus" />{map.sides[1]}</th>
      </tr>
    </thead>
    <tbody>
      {#each day.areas as area (area.state)}
        {const whole = $derived(area.plus + area.minus)}
        <tr>
          <th scope="row">{map.states[area.state]!.name}</th>
          <td>{number(area.plus)}</td>
          <td>{number(area.minus)}</td>
        </tr>
        <tr class="share" aria-hidden="true">
          <td colspan="3">
            <span>
              {#if area.plus > 0}<i class="plus" style:flex-grow={area.plus / whole}></i>{/if}
              {#if area.minus > 0}<i class="minus" style:flex-grow={area.minus / whole}></i>{/if}
            </span>
          </td>
        </tr>
      {/each}
    </tbody>
  </table>
  <dl>
    <dt><Sign kind="front" />Линия фронта</dt>
    <dd>{number(day.lengthKm)} км</dd>
    <dt><Sign kind="zone" />Спорная зона</dt>
    <dd>{number(day.contested)} км²</dd>
  </dl>
  {#each guests as state (state.name)}
    <p class="note">
      {state.name} не воюет, но пропускает войска стороны «{map.sides[state.side > 0 ? 0 : 1]}».
    </p>
  {/each}
</section>

<section>
  <h2>Перемены с {longDate(base.date)}</h2>
  {#if map.stillness}
    <p class="note">{map.stillness}.</p>
  {:else if world.first === world.last}
    <p class="note">Пока посчитан один день. Нажмите «30 дней» внизу, и мир пойдёт дальше.</p>
  {:else if day.date < base.date}
    <p class="note">Показанный день раньше дня сравнения.</p>
  {:else if day.date === base.date}
    <p class="note">Это день сравнения. Выберите на ленте день позже.</p>
  {:else}
    <p class="total">
      <strong>{number(Math.abs(total))} км²</strong>
      прибавила сторона «{map.sides[winner]}»
    </p>
    <dl>
      <dt><Sign kind={winner ? "minus-won" : "plus-won"} />Перешло из рук в руки</dt>
      <dd></dd>
      <dt><Sign kind="base" />Где линия была тогда</dt>
      <dd></dd>
    </dl>
    {#if day.gains.length > 0}
      <h3>Что двигало линию, км²</h3>
      <dl>
        {#each day.gains.slice(0, 8) as gain (gain.speed)}
          <dt>{map.speeds[gain.speed]}</dt>
          <dd>{signed(gain.km2)}</dd>
        {/each}
      </dl>
    {/if}
  {/if}
  {#if !map.stillness && world.first !== world.last}
    <div class="compare">
      <button onclick={() => world.compare(day.date)} disabled={day.date === base.date}>
        Сравнивать с этим днём
      </button>
      {#if base.date !== world.first}
        <button onclick={() => world.compare(world.first)}>С началом мира</button>
      {/if}
    </div>
  {/if}
</section>

{#if period.length > 0}
  <section>
    <h2>События за это время</h2>
    <ol>
      {#each period.slice(0, EVENTS) as event, i (i)}
        <li>
          <button
            class="event"
            onclick={() => event.site !== null && onpick(event.site)}
            disabled={event.site === null}
          >
            <time>{brief(event)}</time>
            <span>
              {#if event.site !== null}<b>{map.sites[event.site]!.name}</b>{/if}
              {change(map, event)}
            </span>
          </button>
        </li>
      {/each}
    </ol>
    {#if period.length > EVENTS}
      <p class="note">Показаны последние {EVENTS} из {number(period.length)}.</p>
    {/if}
  </section>
{/if}

<style>
  section {
    display: grid;
    gap: 9px;
  }

  h1 {
    font-size: 27px;
    letter-spacing: -0.01em;
  }

  h2,
  caption {
    font-size: 16px;
    font-weight: 600;
    text-align: left;
  }

  h3 {
    font-size: 14px;
    font-weight: 500;
    color: var(--soft);
  }

  .date {
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 2px 10px;

    & p {
      color: var(--soft);
    }
  }

  .steps {
    grid-column: 2;
    grid-row: 1 / 3;
    display: flex;
    gap: 5px;

    & button {
      display: grid;
      place-items: center;
      width: 32px;
      height: 32px;
      padding: 0;
    }
    & svg {
      width: 12px;
      fill: none;
      stroke: currentColor;
      stroke-width: 1.8;
    }
  }

  table {
    width: 100%;
    border-collapse: collapse;
    font-variant-numeric: tabular-nums;
  }

  caption {
    padding-bottom: 6px;
  }

  thead th {
    width: 92px;
    padding: 0 0 4px 10px;
    font: 500 13px/1.15 var(--narrow);
    text-align: right;
    vertical-align: bottom;

    & :global(svg) {
      display: block;
      margin: 0 0 4px auto;
    }
  }

  tbody th {
    padding: 4px 0 0;
    font-weight: 400;
    text-align: left;
  }

  tbody td {
    padding: 4px 0 0;
    text-align: right;
  }

  .share td {
    padding: 3px 0 2px;
  }

  .share span {
    display: flex;
    gap: 2px;
    height: 4px;
  }

  .share i {
    flex-basis: 0;
    min-width: 2px;
    border-radius: 2px;

    &.plus {
      background: var(--plus);
    }
    &.minus {
      background: var(--minus);
    }
  }

  dl {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 5px 12px;
    font-variant-numeric: tabular-nums;
  }

  dt {
    display: flex;
    align-items: center;
    gap: 9px;
  }

  dd {
    text-align: right;
  }

  .note {
    color: var(--soft);
    font-size: 14px;
  }

  .total strong {
    display: block;
    font-size: 22px;
    font-weight: 600;
    line-height: 1.25;
  }

  .compare {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .event {
    display: grid;
    grid-template-columns: 52px 1fr;
    gap: 6px;
    width: 100%;
    padding: 5px 6px;
    margin-inline: -6px;
    border: 0;
    background: none;
    font-weight: 400;
    text-align: left;
    line-height: 1.3;

    &:hover:not(:disabled) {
      background: var(--land);
    }
    &:disabled {
      opacity: 1;
    }
    & time {
      color: var(--soft);
    }
    & b {
      display: block;
      font-weight: 500;
    }
  }
</style>
