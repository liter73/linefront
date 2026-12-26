<script lang="ts">
  import type { World } from "../lib/world.svelte";
  import { longDate } from "../lib/format";
  import { about, causes, change, heldBy } from "../lib/sites";

  let { world, id }: { world: World; id: number } = $props();

  const map = $derived(world.map);
  const site = $derived(map.sites[id]!);
  const control = $derived(world.day.control[id] ?? 0);
  const opening = $derived(world.opening[id] ?? 0);
  const fate = $derived(world.events.filter((event) => event.site === id).reverse());
</script>

<section aria-labelledby="site-name">
  <div class="head">
    <h1 id="site-name">{site.name}</h1>
    <button onclick={() => (world.site = null)} aria-label="Закрыть карточку" title="Закрыть карточку">
      <svg viewBox="0 0 12 12"><path d="m1.500 1.500 9 9m0-9-9 9" /></svg>
    </button>
  </div>
  <p>{about(site)}</p>
  <p class="soft">{map.states[site.state]!.name}</p>
</section>

<section>
  <h2>{longDate(world.day.date)}</h2>
  <p class="held">
    <span
      class={{ plus: control > 0, minus: control < 0, contested: Math.abs(control) === 1 }}
    ></span>
    {heldBy(map, control)}
  </p>
</section>

{#if opening !== 0}
  <section>
    <h2>История контроля</h2>
    <ol>
      {#each fate as event, i (i)}
        <li class={{ ahead: event.date > world.day.date }}>
          <button onclick={() => world.show(event.date)} title="Показать этот день на карте">
            <time>{longDate(event.date)}</time>
            <span>{change(map, event)}</span>
            {#if event.causes.length > 0}<small>Причина: {causes(map, event)}</small>{/if}
          </button>
        </li>
      {/each}
      <li>
        <button onclick={() => world.show(world.first)} title="Показать этот день на карте">
          <time>{longDate(world.first)}</time>
          <span>В начале мира. {heldBy(map, opening)}</span>
        </button>
      </li>
    </ol>
  </section>
{/if}

<style>
  section {
    display: grid;
    gap: 6px;
  }

  .head {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: start;
    gap: 10px;

    & button {
      display: grid;
      place-items: center;
      width: 32px;
      height: 32px;
      padding: 0;
    }
    & svg {
      width: 12px;
      stroke: currentColor;
      stroke-width: 1.8;
    }
  }

  h1 {
    font-size: 25px;
    letter-spacing: -0.01em;
  }

  h2 {
    font-size: 16px;
  }

  .soft,
  time {
    color: var(--soft);
  }

  .held {
    display: flex;
    align-items: baseline;
    gap: 9px;

    & span {
      flex: none;
      width: 12px;
      height: 12px;
      border: 3px solid var(--tone, #6d777a);
      border-radius: 50%;
      background: var(--tone, #6d777a);
      translate: 0 1px;
    }
    & .plus {
      --tone: var(--plus);
    }
    & .minus {
      --tone: var(--minus);
    }
    & .contested {
      background: #fff;
    }
  }

  li {
    border-left: 2px solid var(--ink);
    padding-left: 6px;

    &.ahead {
      border-left-style: dotted;
      opacity: 0.6;
    }
  }

  li button {
    display: grid;
    width: 100%;
    padding: 6px;
    border: 0;
    background: none;
    font-weight: 400;
    line-height: 1.35;
    text-align: left;

    &:hover {
      background: var(--land);
    }
  }

  small {
    font-size: 13px;
    color: var(--soft);
  }
</style>
