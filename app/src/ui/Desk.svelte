<script lang="ts">
  /** Открытый мир: карта во весь лист, панель условных знаков справа, лента дат снизу. */
  import type { World } from "../lib/world.svelte";
  import type { LayerName } from "../lib/view.svelte";
  import { View } from "../lib/view.svelte";
  import { credit } from "../lib/tables";
  import Layers from "./Layers.svelte";
  import Map from "./Map.svelte";
  import Scale from "./Scale.svelte";
  import Search from "./Search.svelte";
  import SiteCard from "./SiteCard.svelte";
  import Sources from "./Sources.svelte";
  import Summary from "./Summary.svelte";
  import Timeline from "./Timeline.svelte";

  let { world, onleave }: { world: World; onleave: () => void } = $props();

  const view = new View();
  let search: Search;
  let sources: Sources;
  const absent = $derived<LayerName[]>(world.heights.length === 0 ? ["relief"] : []);
  const author = $derived(credit(world.map.sources));

  function pick(id: number) {
    const { x, y } = world.map.sites[id]!;
    world.site = id;
    view.fly(x, y);
  }

  function key(event: KeyboardEvent) {
    const target = event.target as HTMLElement;
    if (event.code === "KeyF" && event.ctrlKey) {
      event.preventDefault();
      search.focus();
    } else if (event.key === "Escape" && !target.closest("dialog, input")) {
      world.site = null;
    } else if (event.key === " " && !target.closest("button, input, select, dialog")) {
      event.preventDefault();
      if (world.playing) world.pause();
      else if (world.goal === null) world.play();
    }
  }
</script>

<svelte:window onkeydown={key} />

<main>
  <div class="sheet">
    <Map {world} {view} />
    <div class="top">
      <Search bind:this={search} {world} onpick={pick} />
      <div class="tools">
        <Layers {view} {absent} />
        <div class="zoom">
          <button onclick={() => view.scale(1)} aria-label="Приблизить" title="Приблизить">
            <svg viewBox="0 0 14 14"><path d="M7 1.500v11M1.500 7h11" /></svg>
          </button>
          <button onclick={() => view.scale(-1)} aria-label="Отдалить" title="Отдалить">
            <svg viewBox="0 0 14 14"><path d="M1.500 7h11" /></svg>
          </button>
        </div>
      </div>
    </div>
    <div class="bottom">
      <Scale zoom={view.zoom} />
      <p>
        {#if author}<span>{author}</span>{/if}
        <button onclick={() => sources.open()}>Источники данных</button>
      </p>
    </div>
    {#if world.problem}
      <div class="problem" role="alert">
        <p>{world.problem}</p>
        <button onclick={() => (world.problem = null)}>Закрыть</button>
      </div>
    {/if}
  </div>

  <aside>
    <header>
      <p>{world.name}</p>
      <button onclick={onleave}>Все миры</button>
    </header>
    <div class="scroll">
      {#if world.site !== null}
        <SiteCard {world} id={world.site} />
      {:else}
        <Summary {world} onpick={pick} />
      {/if}
    </div>
  </aside>

  <footer><Timeline {world} /></footer>
</main>
<Sources bind:this={sources} sources={world.map.sources} />

<style>
  main {
    height: 100%;
    display: grid;
    grid-template: minmax(0, 1fr) auto / minmax(0, 1fr) 348px;
  }

  .sheet {
    position: relative;
    overflow: hidden;
  }

  footer {
    grid-column: 1 / 3;
  }

  .top,
  .bottom {
    position: absolute;
    inset-inline: 14px;
    display: flex;
    justify-content: space-between;
    pointer-events: none;

    & > :global(*) {
      pointer-events: auto;
    }
  }

  .top {
    top: 14px;
    align-items: start;
  }

  .tools {
    display: flex;
    gap: 8px;
  }

  .zoom {
    display: flex;

    & button {
      display: grid;
      place-items: center;
      width: 36px;
      height: 36px;
      padding: 0;
      border-color: var(--ink);
      background: var(--paper);

      &:first-child {
        border-radius: 3px 0 0 3px;
        border-right: 0;
      }
      &:last-child {
        border-radius: 0 3px 3px 0;
      }
    }
    & svg {
      width: 14px;
      stroke: currentColor;
      stroke-width: 1.8;
    }
  }

  .bottom {
    bottom: 10px;
    align-items: end;

    & p {
      padding: 1px 8px;
      background: rgb(242 244 241 / 0.86);
      font-size: 12.500px;
    }
    & button {
      padding: 0;
      margin-left: 6px;
      border: 0;
      background: none;
      font-size: inherit;
      text-decoration: underline;
      text-underline-offset: 2px;
    }
  }

  .problem {
    position: absolute;
    inset: auto 14px 48px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    padding: 12px 16px;
    border: 1px solid var(--ink);
    border-left-width: 8px;
    border-radius: 3px;
    background: var(--paper);
    user-select: text;
  }

  aside {
    display: grid;
    grid-template-rows: auto minmax(0, 1fr);
    background: var(--paper);
    border-left: 1px solid var(--ink);
  }

  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 14px 10px 20px;
    border-bottom: 1px solid var(--rule);

    & p {
      font-weight: 500;
      line-height: 1.25;
      overflow-wrap: anywhere;
    }
    & button {
      flex: none;
    }
  }

  .scroll {
    display: grid;
    align-content: start;
    gap: 24px;
    padding: 18px 20px 26px;
    overflow-y: auto;
    scrollbar-width: thin;
  }
</style>
