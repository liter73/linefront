<script lang="ts">
  import type { World } from "../lib/world.svelte";
  import { about, search } from "../lib/sites";

  let { world, onpick }: { world: World; onpick: (site: number) => void } = $props();

  let field: HTMLInputElement;
  let text = $state("");
  let open = $state(false);
  let active = $state(0);
  const found = $derived(search(world.map.sites, text, 8));
  const shown = $derived(open && text.trim() !== "");

  export const focus = () => field.select();

  function pick(site: number) {
    text = "";
    open = false;
    field.blur();
    onpick(site);
  }

  function key(event: KeyboardEvent) {
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    const chosen = found[active];
    if (step) active = (active + step + found.length) % (found.length || 1);
    else if (event.key === "Enter" && chosen !== undefined) pick(chosen);
    else if (event.key === "Escape") [text, open] = ["", false];
    else return;
    event.preventDefault();
  }
</script>

<div class="search">
  <input
    bind:this={field}
    bind:value={text}
    type="text"
    placeholder="Найти город или объект"
    aria-label="Найти город или объект"
    role="combobox"
    aria-expanded={shown}
    aria-controls="found"
    aria-autocomplete="list"
    aria-activedescendant={shown && found.length ? `found-${active}` : undefined}
    autocomplete="off"
    spellcheck="false"
    oninput={() => ([open, active] = [true, 0])}
    onfocus={() => (open = true)}
    onblur={() => (open = false)}
    onkeydown={key}
  />
  {#if shown}
    <ul id="found" role="listbox" aria-label="Найдено">
      {#each found as id, i (id)}
        {const site = $derived(world.map.sites[id]!)}
        <!-- svelte-ignore a11y_click_events_have_key_events (клавиши обрабатывает поле) -->
        <li
          id={`found-${i}`}
          role="option"
          aria-selected={i === active}
          onpointerdown={(event) => event.preventDefault()}
          onpointermove={() => (active = i)}
          onclick={() => pick(id)}
        >
          {site.name}
          <span>{about(site)}, {world.map.states[site.state]!.name}</span>
        </li>
      {:else}
        <li class="none">На карте такого названия нет</li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .search {
    position: relative;
    width: 290px;
  }

  input {
    width: 100%;
    height: 36px;
    padding: 0 12px;
    border: 1px solid var(--ink);
    border-radius: 3px;
    background: var(--paper);

    &::placeholder {
      color: var(--soft);
      opacity: 1;
    }
  }

  ul {
    position: absolute;
    top: 40px;
    width: 340px;
    border: 1px solid var(--ink);
    border-radius: 3px;
    background: var(--paper);
    overflow: hidden;
  }

  li {
    padding: 6px 12px;
    line-height: 1.3;
    cursor: pointer;

    &[aria-selected="true"] {
      background: var(--land);
    }
    & span {
      display: block;
      font-size: 13px;
      color: var(--soft);
    }
  }

  .none {
    cursor: default;
    color: var(--soft);
  }
</style>
