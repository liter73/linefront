<script lang="ts">
  import type { WorldInfo } from "./lib/desk";
  import { close } from "./lib/desk";
  import { World } from "./lib/world.svelte";
  import Desk from "./ui/Desk.svelte";
  import Start from "./ui/Start.svelte";

  let world = $state.raw<World | null>(null);

  async function open(info: Promise<WorldInfo>) {
    world = await World.load(await info);
  }

  function leave() {
    world?.pause();
    world?.stop();
    world = null;
    close();
  }
</script>

<svelte:window
  oncontextmenu={(event) => {
    // Меню браузера с «Назад» и «Обновить» в программе не к месту, но в поле нужна вставка.
    if (!(event.target as HTMLElement).closest("input, dialog, [role=alert]")) event.preventDefault();
  }}
/>

{#if world}
  <Desk {world} onleave={leave} />
{:else}
  <Start onopen={open} />
{/if}
